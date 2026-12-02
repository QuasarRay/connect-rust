# Lightweight architecture/security contract for GitHub workflow YAML.
function Invoke-CiSelfTest {
    $files = @(Get-ChildItem -LiteralPath '.github/workflows' -File -Filter '*.yml')
    if ($files.Count -lt 4) { throw 'Expected CI, latest-deps, publish and release workflows.' }
    $taskInvocations = 0
    foreach ($file in $files) {
        $text = [System.IO.File]::ReadAllText($file.FullName)
        if ($text -match '(?m)^\s*shell:\s*(?:bash|sh)\s*$') { throw "Bash shell remains in $($file.Name)." }
        if ($text -match '(?m)^\s*(?:-\s*)?run:\s*[|>]') { throw "Inline run block remains in $($file.Name)." }
        if ($text -match '(?m)^\s*pull_request_target\s*:') { throw "Unsafe privileged pull_request_target in $($file.Name)." }
        $runs = [regex]::Matches($text, '(?m)^\s*(?:-\s*)?run:\s*(\S.*)$')
        foreach ($run in $runs) {
            if ($run.Groups[1].Value -notmatch '^pwsh -NoLogo -NoProfile -File \.github/scripts/Invoke-CiTask\.ps1 -Task [A-Za-z]+$') {
                throw "Non-delegating execution logic in $($file.Name): $($run.Groups[1].Value)"
            }
            $taskInvocations++
        }
        $actions = [regex]::Matches($text, '(?m)^\s*-?\s*uses:\s*([^\s#]+)')
        foreach ($action in $actions) {
            if ($action.Groups[1].Value -notmatch '@[0-9a-f]{40}$') {
                throw "Unpinned action in $($file.Name): $($action.Groups[1].Value)"
            }
        }
    }
    if ($taskInvocations -lt 15) { throw "CI has too few PowerShell task invocations: $taskInvocations" }
    Write-Host "Workflow contract validated: $($files.Count) workflows, $taskInvocations PowerShell task invocations."
}
