# Shared, cross-platform CI primitives. Sourced by Invoke-CiTask.ps1.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$PSNativeCommandUseErrorActionPreference = $false

function Invoke-CiCommand {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string] $FilePath,
        [string[]] $Arguments = @()
    )
    Write-Host ('> {0} {1}' -f $FilePath, ($Arguments -join ' '))
    & $FilePath @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw ('Command failed (exit {0}): {1}' -f $LASTEXITCODE, $FilePath)
    }
}

function Write-CiFileCommand {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][ValidateSet('Output', 'Environment', 'Path')][string] $Kind,
        [string] $Name,
        [Parameter(Mandatory)][string] $Value
    )
    $filename = switch ($Kind) {
        Output { $env:GITHUB_OUTPUT }
        Environment { $env:GITHUB_ENV }
        Path { $env:GITHUB_PATH }
    }
    if ([string]::IsNullOrWhiteSpace($filename)) {
        throw "GitHub Actions file-command environment variable for $Kind is missing."
    }
    if ($Name -match '[\r\n]' -or $Value -match '[\r\n]') {
        throw 'GitHub Actions file-command values must not contain newlines.'
    }
    $line = if ($Kind -eq 'Path') { $Value } else { '{0}={1}' -f $Name, $Value }
    Add-Content -LiteralPath $filename -Value $line -Encoding utf8
}

function Get-LockedPackageVersion {
    param([Parameter(Mandatory)][string] $Package)
    $text = [System.IO.File]::ReadAllText((Join-Path (Get-Location) 'Cargo.lock'))
    $parts = [regex]::Split($text, '(?m)^\[\[package\]\]\s*$')
    foreach ($part in $parts) {
        $name = [regex]::Match($part, '(?m)^name\s*=\s*"([^"]+)"\s*$')
        if ($name.Success -and $name.Groups[1].Value -eq $Package) {
            $version = [regex]::Match($part, '(?m)^version[ \t]*=[ \t]*"([0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?)"[ \t]*)
            if (-not $version.Success) { throw "No version for $Package in Cargo.lock" }
            return $version.Groups[1].Value
        }
    }
    throw "$Package was not found in Cargo.lock"
}

function Assert-ReleaseTag {
    $tag = [regex]::Match(
        $env:GITHUB_REF,
        '^refs/tags/v(?<version>[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)$'
    )
    if (-not $tag.Success) {
        throw "Publishing or releasing requires refs/tags/vMAJOR.MINOR.PATCH, not: $env:GITHUB_REF"
    }
    $version = $tag.Groups['version'].Value
    foreach ($crate in @('connectrpc', 'connectrpc-codegen', 'connectrpc-types', 'connectrpc-build', 'connectrpc-health', 'connectrpc-reflection')) {
        $manifest = [System.IO.File]::ReadAllText((Join-Path $crate 'Cargo.toml'))
        $declared = [regex]::Match($manifest, '(?m)^version\s*=\s*"([^"]+)"\s*$')
        if (-not $declared.Success -or $declared.Groups[1].Value -ne $version) {
            throw "Release tag version $version does not match $crate/Cargo.toml."
        }
    }
}

function Get-CiLockedArgs {
    if ($env:CI) { return @('--locked') }
    return @()
}

function Test-CiHttpReady {
    param(
        [Parameter(Mandatory)][string] $Uri,
        [string] $Method = 'GET',
        [string] $ContentType = '',
        [string] $Body = ''
    )
    try {
        $params = @{
            Uri = $Uri
            Method = $Method
            TimeoutSec = 2
            ErrorAction = 'Stop'
        }
        if ($ContentType) { $params.ContentType = $ContentType }
        if ($Body) { $params.Body = $Body }
        $response = Invoke-WebRequest @params
        return $response.StatusCode -ge 200 -and $response.StatusCode -lt 300
    } catch {
        return $false
    }
}

function Wait-CiServer {
    param(
        [Parameter(Mandatory)][System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)][string] $Uri,
        [string] $Method = 'GET',
        [string] $ContentType = '',
        [string] $Body = ''
    )
    for ($i = 0; $i -lt 60; $i++) {
        $Process.Refresh()
        if ($Process.HasExited) { throw 'Example server exited before becoming ready.' }
        if (Test-CiHttpReady -Uri $Uri -Method $Method -ContentType $ContentType -Body $Body) { return }
        Start-Sleep -Milliseconds 150
    }
    throw "Example server did not become ready: $Uri"
}

function Stop-CiServer {
    param([System.Diagnostics.Process] $Process)
    if ($null -ne $Process) {
        $Process.Refresh()
        if (-not $Process.HasExited) {
            Stop-Process -Id $Process.Id -Force -ErrorAction SilentlyContinue
            $Process.WaitForExit(5000) | Out-Null
        }
        $Process.Dispose()
    }
}
)
            if (-not $version.Success) { throw "No version for $Package in Cargo.lock" }
            return $version.Groups[1].Value
        }
    }
    throw "$Package was not found in Cargo.lock"
}

function Assert-ReleaseTag {
    $tag = [regex]::Match(
        $env:GITHUB_REF,
        '^refs/tags/v(?<version>\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)$'
    )
    if (-not $tag.Success) {
        throw "Publishing or releasing requires refs/tags/vMAJOR.MINOR.PATCH, not: $env:GITHUB_REF"
    }
    $version = $tag.Groups['version'].Value
    foreach ($crate in @('connectrpc', 'connectrpc-codegen', 'connectrpc-types', 'connectrpc-build', 'connectrpc-health', 'connectrpc-reflection')) {
        $manifest = [System.IO.File]::ReadAllText((Join-Path $crate 'Cargo.toml'))
        $declared = [regex]::Match($manifest, '(?m)^version\s*=\s*"([^"]+)"\s*$')
        if (-not $declared.Success -or $declared.Groups[1].Value -ne $version) {
            throw "Release tag version $version does not match $crate/Cargo.toml."
        }
    }
}

function Get-CiLockedArgs {
    if ($env:CI) { return @('--locked') }
    return @()
}

function Test-CiHttpReady {
    param(
        [Parameter(Mandatory)][string] $Uri,
        [string] $Method = 'GET',
        [string] $ContentType = '',
        [string] $Body = ''
    )
    try {
        $params = @{
            Uri = $Uri
            Method = $Method
            TimeoutSec = 2
            ErrorAction = 'Stop'
        }
        if ($ContentType) { $params.ContentType = $ContentType }
        if ($Body) { $params.Body = $Body }
        $response = Invoke-WebRequest @params
        return $response.StatusCode -ge 200 -and $response.StatusCode -lt 300
    } catch {
        return $false
    }
}

function Wait-CiServer {
    param(
        [Parameter(Mandatory)][System.Diagnostics.Process] $Process,
        [Parameter(Mandatory)][string] $Uri,
        [string] $Method = 'GET',
        [string] $ContentType = '',
        [string] $Body = ''
    )
    for ($i = 0; $i -lt 60; $i++) {
        $Process.Refresh()
        if ($Process.HasExited) { throw 'Example server exited before becoming ready.' }
        if (Test-CiHttpReady -Uri $Uri -Method $Method -ContentType $ContentType -Body $Body) { return }
        Start-Sleep -Milliseconds 150
    }
    throw "Example server did not become ready: $Uri"
}

function Stop-CiServer {
    param([System.Diagnostics.Process] $Process)
    if ($null -ne $Process) {
        $Process.Refresh()
        if (-not $Process.HasExited) {
            Stop-Process -Id $Process.Id -Force -ErrorAction SilentlyContinue
            $Process.WaitForExit(5000) | Out-Null
        }
        $Process.Dispose()
    }
}
