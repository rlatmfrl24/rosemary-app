<#
.SYNOPSIS
Previews, applies or resumes Rosemary Next archive cleanup.
.DESCRIPTION
Use Hash for identical archives, then Editions for matching normalized titles.
Preview writes a JSON report. Apply permanently deletes only verified items in
that report. Resume continues the original preview or previously started apply.
.EXAMPLE
.\organize-library.ps1 -Stage Hash
.EXAMPLE
.\organize-library.ps1 -Apply 0123456789abcdef0123456789abcdef
.EXAMPLE
.\organize-library.ps1 -Stage Editions
.EXAMPLE
.\organize-library.ps1 -Resume 0123456789abcdef0123456789abcdef
#>
[CmdletBinding(DefaultParameterSetName='Preview')]
param(
    [Parameter(ParameterSetName='Preview')]
    [ValidateSet('Hash','Editions')]
    [string]$Stage = 'Hash',
    [Parameter(Mandatory,ParameterSetName='Apply')][ValidatePattern('^[0-9a-f]{32}$')][string]$Apply,
    [Parameter(Mandatory,ParameterSetName='Resume')][ValidatePattern('^[0-9a-f]{32}$')][string]$Resume,
    [string]$DataDir,
    [string]$CliPath
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$arguments = @('curation','organize')
if ($PSCmdlet.ParameterSetName -eq 'Preview') {
    $arguments += @('preview', $Stage)
} elseif ($PSCmdlet.ParameterSetName -eq 'Apply') {
    $arguments += @('apply', $Apply)
} else {
    $arguments += @('resume', $Resume)
}
if ($DataDir) {
    $arguments += @('--data-dir', (Resolve-Path -LiteralPath $DataDir).Path)
}
if ($CliPath) {
    & (Resolve-Path -LiteralPath $CliPath).Path @arguments
    exit $LASTEXITCODE
}
$cargo = Get-Command cargo -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if (!$cargo -and $env:CARGO_HOME) {
    $candidate = Join-Path $env:CARGO_HOME 'bin/cargo.exe'
    if (Test-Path -LiteralPath $candidate) { $cargo = Get-Item -LiteralPath $candidate }
}
if (!$cargo) {
    $candidate = Join-Path $root 'target/release/rosemary.exe'
    if (!(Test-Path -LiteralPath $candidate)) {
        $candidate = Join-Path $root 'target/debug/rosemary.exe'
        if (!(Test-Path -LiteralPath $candidate)) { throw '빌드한 rosemary.exe를 -CliPath로 지정해주세요.' }
    }
    & $candidate @arguments
} else {
    Push-Location -LiteralPath $root
    try {
        $cargoPath = if ($cargo -is [System.IO.FileInfo]) { $cargo.FullName } else { $cargo.Source }
        & $cargoPath run --quiet --release -p rosemary-cli -- @arguments
    } finally {
        Pop-Location
    }
}
exit $LASTEXITCODE
