# Lightweight architecture/security contract for GitHub workflow YAML.
function Invoke-CiSelfTest {
    $files = @(Get-ChildItem -LiteralPath '.github/workflows' -File -Filter '*.yml')
    if ($files.Count -lt 4) {
        throw 'Expected CI, latest-deps, publish and release workflows.'
    }
    $taskInvocations = 0
    foreach ($file in $files) {
        $text = [System.IO.File]::ReadAllText($file.FullName)
        if ($text -match '(?m)^[ \t]*shell:[ \t]*(?:bash|sh)[ \t]*$') {
            throw "Bash shell remains in $($file.Name)."
        }
        if ($text -match '(?m)^[ \t]*(?:-[ \t]*)?run:[ \t]*[|>]') {
            throw "Inline run block remains in $($file.Name)."
        }
        if ($text -match '(?m)^[ \t]*pull_request_target[ \t]*:') {
            throw "Unsafe privileged pull_request_target in $($file.Name)."
        }
        if ($text -notmatch '(?m)^defaults:[ \t]*\r?\n[ \t]+run:[ \t]*\r?\n[ \t]+shell:[ \t]*pwsh[ \t]*$') {
            throw "PowerShell default shell missing in $($file.Name)."
        }
        $runs = [regex]::Matches($text, '(?m)^[ \t]*(?:-[ \t]*)?run:[ \t]*(\S.*)$')
        foreach ($run in $runs) {
            if ($run.Groups[1].Value -notmatch '^\./\.github/scripts/Invoke-CiTask\.ps1 -Task [A-Za-z0-9]+$') {
                throw "Non-delegating execution logic in $($file.Name): $($run.Groups[1].Value)"
            }
            $taskInvocations++
        }
        $actions = [regex]::Matches($text, '(?m)^[ \t]*-?[ \t]*uses:[ \t]*([^\s#]+)')
        foreach ($action in $actions) {
            if ($action.Groups[1].Value -notmatch '@[0-9a-f]{40}$') {
                throw "Unpinned action in $($file.Name): $($action.Groups[1].Value)"
            }
        }
    }
    if ($taskInvocations -lt 15) {
        throw "CI has too few PowerShell task invocations: $taskInvocations"
    }
    Write-Host "Workflow contract validated: $($files.Count) workflows, $taskInvocations task invocations."
}

function Invoke-CiScriptLint {
    $files = @(Get-ChildItem -LiteralPath '.github/scripts' -Filter '*.ps1' -File -Recurse)
    if ($files.Count -lt 6) { throw 'Expected all modular PowerShell CI scripts.' }
    foreach ($file in $files) {
        $tokens = $null
        $errors = $null
        $null = [System.Management.Automation.Language.Parser]::ParseFile(
            $file.FullName, [ref] $tokens, [ref] $errors
        )
        if ($errors.Count -gt 0) {
            $details = ($errors | ForEach-Object { $_.ToString() }) -join '; '
            throw "PowerShell parse error in $($file.Name): $details"
        }
        $contents = [System.IO.File]::ReadAllText($file.FullName)
        if ($contents -match '(?im)\b(?:Invoke-Expression|iex)[ \t]') {
            throw "Unsafe dynamic PowerShell execution in $($file.Name)"
        }
    }

    # Verify failures from native programs never silently become green jobs.
    $failureObserved = $false
    try {
        Invoke-CiCommand -FilePath 'pwsh' -Arguments @('-NoProfile', '-Command', 'exit 47')
    } catch {
        if ($_.Exception.Message -like 'Command failed (exit 47)*') {
            $failureObserved = $true
        } else {
            throw
        }
    }
    if (-not $failureObserved) { throw 'Native command exit status did not propagate.' }
    # The intentionally failing native test leaves LASTEXITCODE=47. Clear it,
    # otherwise the outer pwsh process reports a false-negative CI failure.
    $global:LASTEXITCODE = 0
    Write-Host "Parsed and linted $($files.Count) scripts; native error propagation verified."
}
