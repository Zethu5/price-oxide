$ErrorActionPreference = 'Stop'
$helper = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../src/update.ps1')
$root = Join-Path ([IO.Path]::GetTempPath()) ('price-oxide-update-test-' + [guid]::NewGuid().ToString('N'))
$fixture = @'
function Invoke-WebRequest($Uri, [switch]$UseBasicParsing, $TimeoutSec, $OutFile) {
    if ($ProgressPreference -ne 'SilentlyContinue') { throw 'Download progress is enabled.' }
    [IO.File]::WriteAllText($OutFile, 'new executable')
}
function Start-Process($FilePath, $WorkingDirectory, [switch]$PassThru) {
    $failed = $env:OXIDE_TEST_CASE -eq 'restart' -and [IO.File]::ReadAllText($FilePath) -eq 'new executable'
    $process = [pscustomobject]@{ HasExited = $failed; MainWindowHandle = [IntPtr]1; MainWindowTitle = 'Price Oxide'; Responding = $true }
    $process | Add-Member -MemberType ScriptMethod -Name Refresh -Value {}
    $process
}
function Add-Type($Name, $Namespace, $MemberDefinition, $AssemblyName) {
    if (!$AssemblyName) {
        Microsoft.PowerShell.Utility\Add-Type -Name $Name -Namespace $Namespace -MemberDefinition $MemberDefinition
    }
}
'@
# Keep ordinary error dialogs out of an unattended test.
$helper = $helper.Replace("[void][Windows.Forms.MessageBox]::Show(`$message, 'Price Oxide Update', 'OK', 'Error')", 'Write-Output $message')
$engine = Join-Path $PSHOME 'powershell.exe'
try {
    foreach ($case in 'success', 'checksum', 'restart') {
        $folder = Join-Path $root $case
        [void][IO.Directory]::CreateDirectory($folder)
        $exe = Join-Path $folder 'price-oxide-test.exe'
        [IO.File]::WriteAllText($exe, 'old executable')
        $sha = [Security.Cryptography.SHA256]::Create()
        $digest = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes('new executable'))).Replace('-', '')
        $sha.Dispose()
        $env:PRICE_OXIDE_UPDATE_EXE = $exe
        $env:PRICE_OXIDE_UPDATE_LOCK = Join-Path $folder 'update.lock'
        $env:PRICE_OXIDE_UPDATE_URL = 'unused'
        $env:PRICE_OXIDE_UPDATE_SHA256 = if ($case -eq 'checksum') { '0' * 64 } else { $digest }
        $env:PRICE_OXIDE_UPDATE_SIZE = '14'
        $env:OXIDE_TEST_CASE = $case
        $output = & $engine -NoProfile -NonInteractive -Command ($fixture + "`n" + $helper)
        $code = $LASTEXITCODE
        $timings = Get-Content -Raw -LiteralPath (Join-Path $folder 'update.log')
        if ($timings -notmatch '(?m)^Download executable: \d+ ms \(total: \d+ ms\)') { throw "Missing download timing: $case" }
        if ($case -eq 'success') {
            if ($timings -notmatch '(?m)^Clean up: \d+ ms \(total: \d+ ms\)') { throw 'Missing final timing' }
            if ($code -ne 0 -or [IO.File]::ReadAllText($exe) -ne 'new executable') { throw "Replacement failed: $output" }
        } else {
            if ($timings -notmatch '(?m)^Update failed: \d+ ms \(total: \d+ ms\)') { throw "Missing failure timing: $case" }
            $expected = if ($case -eq 'checksum') { 'did not pass verification' } else { 'did not open Settings' }
            if ($code -ne 1 -or $output -notlike "*$expected*" -or [IO.File]::ReadAllText($exe) -ne 'old executable') {
                throw "Recovery failed in $case test: $output"
            }
        }
        if (Get-ChildItem -LiteralPath $folder -Directory) { throw "Update staging directory was not removed: $case" }
        Write-Output "Update helper passed: $case"
    }
} finally {
    if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
}
