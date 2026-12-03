# Core compilation, tests, lints, formatting and reproducibility checks.
function Invoke-QualityTask {
    param([Parameter(Mandatory)][string] $Task)
    switch ($Task) {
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
            # Run the timing-sensitive 3,000-call HTTP/2 stress test in its own
            # test process, still mandatory, without unrelated tests running in
            # parallel on the same runner. Preserve parallelism for the rest.
            $h2Stress = 'server::tests::http2_early_return_keeps_connection_alive_under_small_frames'
            Invoke-CiCommand cargo @('test', '--locked', '-p', 'connectrpc', '--all-features', '--lib', $h2Stress, '--', '--exact')
            Invoke-CiCommand cargo @('test', '--locked', '--workspace', '--all-features', '--', '--skip', $h2Stress)
        }
        H3Smoke {
            Invoke-CiCommand cargo @('test', '--locked', '-p', 'connectrpc', '--all-features', '--test', 'h3_multipath')
            Invoke-CiCommand cargo @('test', '--locked', '-p', 'connectrpc', '--all-features', '--test', 'h3_reconnect')
            # This must compile and exercise both H3Client and H3Server without
            # enabling the legacy client/server or the default features.
            Invoke-CiCommand cargo @('test', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'h3', '--test', 'h3_multipath')
            Invoke-CiCommand cargo @('test', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'h3', '--test', 'h3_reconnect')
            # Generated client + server round trips over native multipath H3.
            Invoke-CiCommand cargo @('test', '--locked', '-p', 'eliza-example', '--features', 'h3', '--test', 'h3_generated')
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
                @('check', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'h3'),
                @('check', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'server'),
                @('check', '--locked', '-p', 'connectrpc', '--no-default-features', '--features', 'axum,server')
            )
            foreach ($commandArgs in $commands) { Invoke-CiCommand cargo $commandArgs }
        }
        Latest {
            Invoke-CiCommand cargo @('update', '--verbose')
            Invoke-CiCommand cargo @('test', '--workspace', '--all-features')
            Invoke-CiCommand cargo @('test', '-p', 'connectrpc', '--no-default-features')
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
