# Fail-closed publishing and reproducible binary release helpers.
function Invoke-DeliveryTask {
    param([Parameter(Mandatory)][string] $Task)
    switch ($Task) {
        Publish {
            $dryRun = $env:CI_DRY_RUN -eq 'true'
            if (-not $dryRun) { Assert-ReleaseTag }
            $crates = @('connectrpc', 'connectrpc-codegen', 'connectrpc-types', 'connectrpc-build', 'connectrpc-health', 'connectrpc-reflection')
            foreach ($crate in $crates) {
                $publishArgs = @('publish', '--locked', '-p', $crate)
                if ($dryRun) {
                    # Workspace-dependent crates may not resolve until tier-1
                    # versions exist on crates.io; keep that limitation visible.
                    if ($crate -in @('connectrpc-build', 'connectrpc-health', 'connectrpc-reflection')) {
                        Write-Warning "Skipping dry-run of ${crate}: unpublished workspace dependencies may be unavailable on crates.io."
                        continue
                    }
                    $publishArgs += '--dry-run'
                }
                $log = Join-Path $env:RUNNER_TEMP "publish-$crate.log"
                & cargo @publishArgs 2>&1 | Tee-Object -FilePath $log
                $status = $LASTEXITCODE
                if ($status -ne 0) {
                    $namePattern = [regex]::Escape($crate)
                    $already = Select-String -Path $log -Pattern (
                        "(?:$namePattern.*already (?:exists|uploaded)|already (?:exists|uploaded).*$namePattern)"
                    ) -Quiet
                    if (-not $dryRun -and $already) {
                        Write-Host "::notice::$crate already published at this version; continuing."
                        continue
                    }
                    throw "Publish failed for $crate with exit code $status"
                }
            }
        }
        ReleaseBuild {
            Assert-ReleaseTag
            if ($env:TARGET -match 'linux-musl$') {
                if ($env:RUNNER_OS -ne 'Linux') { throw 'musl toolchain requires Linux runner.' }
                Invoke-CiCommand sudo @('apt-get', 'update')
                Invoke-CiCommand sudo @('apt-get', 'install', '-y', 'musl-tools')
                $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'musl-gcc'
                $env:CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER = 'musl-gcc'
            }
            Invoke-CiCommand cargo @('build', '--locked', '--release', '--target', $env:TARGET, '--bin', 'protoc-gen-connect-rust')
        }
        ReleasePackage {
            Assert-ReleaseTag
            $ext = if ($env:RUNNER_OS -eq 'Windows') { '.exe' } else { '' }
            $name = "protoc-gen-connect-rust-$env:GITHUB_REF_NAME-$env:PLATFORM_NAME$ext"
            $source = "target/$env:TARGET/release/protoc-gen-connect-rust$ext"
            if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "Binary not found: $source" }
            New-Item -ItemType Directory -Force -Path dist | Out-Null
            Copy-Item -LiteralPath $source -Destination (Join-Path 'dist' $name)
            Write-Host "Packaged $name"
        }
        ReleaseChecksums {
            Assert-ReleaseTag
            $files = @(Get-ChildItem -LiteralPath artifacts -File -Filter 'protoc-gen-connect-rust-*' | Where-Object { $_.Extension -notin @('.sig', '.pem') } | Sort-Object Name)
            if ($files.Count -ne 5) { throw "Expected five target binaries, found $($files.Count)." }
            $checksums = foreach ($file in $files) {
                $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
                "$hash  $($file.Name)"
            }
            $checksums | Set-Content -LiteralPath 'artifacts/checksums-sha256.txt' -Encoding utf8
            $checksums | ForEach-Object { Write-Host $_ }
        }
        ReleaseSign {
            Assert-ReleaseTag
            $files = @(Get-ChildItem -LiteralPath artifacts -File -Filter 'protoc-gen-connect-rust-*' | Where-Object { $_.Extension -notin @('.sig', '.pem') })
            if ($files.Count -ne 5) { throw "Refusing to sign an incomplete release: $($files.Count) assets" }
            foreach ($file in $files) {
                Invoke-CiCommand cosign @('sign-blob', '--yes', '--output-signature', "$($file.FullName).sig", '--output-certificate', "$($file.FullName).pem", $file.FullName)
            }
        }
        default { throw "Unrecognized delivery task: $Task" }
    }
}
