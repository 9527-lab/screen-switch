param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$NotesFile,
    [switch]$BuildOnly
)
$ErrorActionPreference = 'Stop'
$arguments = @('run', 'release:updater', 'windows', $Version)
if ($NotesFile) { $arguments += @('--notes-file', (Resolve-Path -LiteralPath $NotesFile).Path) }
if ($BuildOnly) { $arguments += '--build-only' }
Push-Location (Join-Path $PSScriptRoot '..')
try {
    & pnpm @arguments
    $result = $LASTEXITCODE
} finally {
    Pop-Location
}
exit $result
