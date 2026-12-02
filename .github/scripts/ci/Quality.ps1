# Core compilation, tests, lints, formatting and reproducibility checks.
function Invoke-QualityTask {
    param([Parameter(Mandatory)][string] $Task)
    switch ($Task) {
        BootstrapLock {
            Invoke-CiCommand cargo @('generate-lockfile')
            $bytes = [System.IO.File]::ReadAllBytes((Join-Path (Get-Location) 'Cargo.lock'))
            $encoded = [Convert]::ToBase64String($bytes)
            Write-Host 'CARGO_LOCK_BEGIN'
            for ($offset = 0; $offset -lt $encoded.Length; $offset += 2048) {
                $length = [Math]::Min(2048, $encoded.Length - $offset)
                Write-Host ('CARGO_LOCK_CHUNK:' + $encoded.Substring($offset, $length))
            }
            Write-Host 'CARGO_LOCK_END'
        }
        Check {
            Invoke-CiCommand cargo @('check', '--locked', '--workspace', '--all-features', '--all-targets')
        }
        MsrvVersion {
            $m = Select-String -Path Cargo.toml -Pattern '^rust-version[ \t]*=[ \t]*"([0-9]+\.[0-9]+(?:\.[0-9]+)?)"' | Select-Object -First 1
            if ($null -eq $m) { throw 'Workspace rust-version is missing.' }
            Write-CiFileCommand -Kind Output -Name version -Value $m.Matches[0].Groups[1].Value
        }
        MsrvCheck {
            Invoke-CiCommand cargo @('check', '--locked', '--workspace', '--all-features', '--all-targets')
        }
        Test {
            Invoke-CiCommand cargo @('test', '--locked', '--workspace', '--all-features')
        }
        Clippy {
            Invoke-CiCommand cargo @('clippy', '--locked', '--workspace', '--all-features', '--all-targets', '--', '-D', 'warnings')
            Invoke-CiCommand cargo @('clippy', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'server', '--all-targets', '--', '-D', 'warnings')
            Invoke-CiCommand cargo @('clippy', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'axum,server', '--all-targets', '--', '-D', 'warnings')
        }
        Format {
            Invoke-CiCommand cargo @('+nightly-2026-02-27', 'fmt', '--all', '--', '--check')
        }
        Docs {
            $env:RUSTDOCFLAGS = '-Dwarnings'
            Invoke-CiCommand cargo @('doc', '--locked', '--workspace', '--all-features', '--no-deps')
        }
        Minimal {
            $commands = @(
                @('check', '--locked', '-p', 'connectrpc', '--no-default-features'),
                @('test', '--locked', '-p', 'connectrpc', '--no-default-features'),
                @('check', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'server'),
                @('check', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'axum,server'),
                @('check', '--locked', '-p', 'connectrpc-types', '--no-default-features'),
                @('test', '--locked', '-p', 'connectrpc-types', '--no-default-features'),
                @('check', '--locked', '-p', 'connectrpc-types', '--no-default-features', '--features', 'json'),
                @('check', '--locked', '-p', 'connectrpc-types', '--no-default-features', '--features', 'views')
            )
            foreach ($commandArgs in $commands) { Invoke-CiCommand cargo $commandArgs }
        }
        Latest {
            Invoke-CiCommand cargo @('update', '--verbose')
            Invoke-CiCommand cargo @('test', '--workspace', '--all-features')
            Invoke-CiCommand cargo @('test', '-p', 'connectrpc', '--no-default-features')
            Invoke-CiCommand cargo @('check', '-p', 'connectrpc-types', '--no-default-features', '--features', 'views')
        }
        ReleaseVerify {
            if ($env:GITHUB_REF -like 'refs/tags/*') { Assert-ReleaseTag }
            Invoke-CiCommand cargo @('check', '--locked', '--workspace', '--all-features', '--all-targets')
            Invoke-CiCommand cargo @('test', '--locked', '--workspace', '--all-features')
            Invoke-CiCommand cargo @('clippy', '--locked', '--workspace', '--all-features', '--all-targets', '--', '-D', 'warnings')
        }
        default { throw "Unrecognized quality task: $Task" }
    }
}
