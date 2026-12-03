# Generated-code, conformance, example and browser integration tasks.
function Invoke-IntegrationTask {
    param([Parameter(Mandatory)][string] $Task)
    switch ($Task) {
        InstallChangie {
            $version = '1.24.2'
            $expected = '31535a9d8dc548d6d8f315762bfd5b1fba34e707b7600748c8bb8a609649007d'
            $archive = Join-Path $env:RUNNER_TEMP 'changie.tar.gz'
            $destination = Join-Path $env:RUNNER_TEMP 'changie-bin'
            New-Item -ItemType Directory -Force -Path $destination | Out-Null
            $url = "https://github.com/miniscruff/changie/releases/download/v$version/changie_$version" + '_linux_amd64.tar.gz'
            Invoke-WebRequest -Uri $url -OutFile $archive -TimeoutSec 120
            $digest = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($digest -ne $expected) { throw "Changie archive checksum mismatch: $digest" }
            Invoke-CiCommand tar @('-xzf', $archive, '-C', $destination, 'changie')
            Write-CiFileCommand -Kind Path -Value $destination
            Invoke-CiCommand (Join-Path $destination 'changie') @('--version')
        }
        Changelog {
            Invoke-CiCommand changie @('merge')
            Invoke-CiCommand git @('diff', '--exit-code', '--', 'CHANGELOG.md')
        }
        BuffaVersion {
            # Checked-in generated files use the 0.9.1 codegen output.
            # Do not silently select the newer runtime dependency version from Cargo.lock.
            $version = '0.9.1'
            Write-CiFileCommand -Kind Output -Name version -Value $version
        }
        LinkBuffa {
            $root = (Get-Location).Path
            $destination = Join-Path (Split-Path -Parent $root) 'buffa'
            $source = Join-Path $root 'buffa'
            if (-not (Test-Path -LiteralPath $source -PathType Container)) {
                throw 'Expected anthropics/buffa checkout at ./buffa'
            }
            if (Test-Path -LiteralPath $destination) {
                throw "Refusing to overwrite existing buffa path: $destination"
            }
            New-Item -ItemType SymbolicLink -Path $destination -Target $source | Out-Null
        }
        Generated {
            # Avoid Go-Task's platform shell and generate with native PowerShell.
            Invoke-CiCommand cargo @('build', '--locked', '--release', '-p', 'connectrpc-codegen', '--bin', 'protoc-gen-connect-rust')
            Invoke-CiCommand cargo @('build', '--release', '--manifest-path', '../buffa/Cargo.toml', '-p', 'protoc-gen-buffa', '-p', 'protoc-gen-buffa-packaging')
            $directories = @(
                'examples/eliza', 'examples/multiservice', 'conformance',
                'benches/rpc', 'connectrpc-health', 'connectrpc-reflection'
            )
            foreach ($directory in $directories) {
                Push-Location $directory
                try {
                    if ($directory -in @('conformance', 'connectrpc-reflection')) { $env:BUF_TOKEN = '' }
                    Invoke-CiCommand buf @('generate')
                    if ($directory -eq 'examples/multiservice') {
                        Invoke-CiCommand buf @('build', '-o', 'descriptor/services.fds.bin')
                    }
                    if ($directory -eq 'connectrpc-reflection') {
                        Invoke-CiCommand buf @(
                            'build', 'buf.build/grpc/grpc',
                            '--path', 'grpc/reflection/v1/reflection.proto',
                            '--path', 'grpc/reflection/v1alpha/reflection.proto',
                            '-o', 'descriptor/reflection.fds.bin'
                        )
                    }
                } finally { Pop-Location }
            }
            $paths = @(
                'conformance/src/generated',
                'examples/eliza/src/generated',
                'examples/multiservice/src/generated',
                'benches/rpc/src/generated',
                'connectrpc-health/src/generated',
                'connectrpc-reflection/src/generated'
            )
            Invoke-CiCommand git (@('diff', '--exit-code', '--') + $paths)
            # Untracked output is also a regeneration mismatch.
            $untracked = & git ls-files --others --exclude-standard -- @paths
            if ($LASTEXITCODE -ne 0) { throw 'git ls-files failed' }
            if ($untracked) { throw "Generation created untracked files: $($untracked -join ', ')" }
        }
        Examples {
            $address = if ($env:ADDR) { $env:ADDR } else { '127.0.0.1:8080' }
            $env:ADDR = $address
            Invoke-CiCommand cargo @('build', '--locked', '-p', 'multiservice-example', '--bin', 'multiservice-server')
            $binary = Join-Path (Get-Location) 'target/debug/multiservice-server'
            $server = Start-Process -FilePath $binary -PassThru -NoNewWindow
            try {
                Wait-CiServer -Process $server -Uri "http://$address/health"
                Invoke-CiCommand cargo @('run', '--locked', '-p', 'multiservice-example', '--bin', 'multiservice-client')
            } finally { Stop-CiServer -Process $server }
        }
        DownloadConformance {
            $version = 'v1.0.5'
            if ($env:RUNNER_OS -ne 'Linux' -or $env:RUNNER_ARCH -ne 'X64') {
                throw "Conformance download supports Linux X64; got $env:RUNNER_OS/$env:RUNNER_ARCH"
            }
            $binDir = Join-Path (Get-Location) 'conformance/bin'
            New-Item -ItemType Directory -Force -Path $binDir | Out-Null
            $archive = Join-Path $env:RUNNER_TEMP 'connectconformance.tar.gz'
            $name = "connectconformance-$version-Linux-x86_64.tar.gz"
            $url = "https://github.com/connectrpc/conformance/releases/download/$version/$name"
            Invoke-WebRequest -Uri $url -OutFile $archive -TimeoutSec 180
            $expected = '7d4d1f36980debf900b12514c8d51107245e9195b3c581e61fa165fd95c94284'
            $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actual -ne $expected) { throw "Conformance archive checksum mismatch: $actual" }
            Invoke-CiCommand tar @('-xzf', $archive, '-C', $binDir)
            $binary = Join-Path $binDir 'connectconformance'
            if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) {
                throw 'Conformance archive did not contain connectconformance'
            }
            Invoke-CiCommand chmod @('+x', $binary)
        }
        Conformance {
            $mode = $env:CI_CONFORMANCE_MODE
            if ($mode -notin @('server', 'client')) { throw 'Expected CI_CONFORMANCE_MODE=server|client' }
            $config = "conformance/config/connect-only.yaml"
            $binary = 'conformance-server'
            if ($mode -eq 'client') {
                $config = 'conformance/config/client-connect-only.yaml'
                $binary = 'conformance-client'
            }
            Invoke-CiCommand cargo @('build', '--locked', '--release', '-p', 'connectrpc-conformance', '--bin', $binary)
            Invoke-CiCommand './conformance/bin/connectconformance' @('--mode', $mode, '--conf', $config, '--', "./target/release/$binary")
        }
        InstallWasmPack {
            # Cargo installation avoids downloading and executing an unverified shell installer.
            Invoke-CiCommand cargo @('install', '--locked', '--version', '0.13.1', 'wasm-pack')
        }
        Wasm {
            Invoke-CiCommand cargo @('check', '--locked', '-p', 'connectrpc', '--no-default-features', '--target', 'wasm32-unknown-unknown')
            Invoke-CiCommand cargo @('check', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'gzip', '--target', 'wasm32-unknown-unknown')
            Invoke-CiCommand cargo @('build', '--locked', '-p', 'eliza-example', '--bin', 'eliza-server')
            $binary = Join-Path (Get-Location) 'target/debug/eliza-server'
            $address = if ($env:ADDR) { $env:ADDR } else { '127.0.0.1:8080' }
            $server = Start-Process -FilePath $binary -ArgumentList @('--addr', $address) -PassThru -NoNewWindow
            try {
                Wait-CiServer -Process $server -Uri "http://$address/connectrpc.eliza.v1.ElizaService/Say" -Method 'POST' -ContentType 'application/json' -Body '{"sentence":"healthcheck"}'
                Invoke-CiCommand wasm-pack @('test', '--headless', '--firefox', 'examples/wasm-client')
            } finally { Stop-CiServer -Process $server }
        }
        default { throw "Unrecognized integration task: $Task" }
    }
}
