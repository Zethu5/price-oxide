$ErrorActionPreference = 'Stop'

function Get-AppProcesses {
    $name = [IO.Path]::GetFileNameWithoutExtension($exe)
    foreach ($process in [Diagnostics.Process]::GetProcessesByName($name)) {
        if ($process.Path -eq $exe) { $process }
    }
}

function Close-App {
    $processes = @(Get-AppProcesses)
    $overlay = [Oxide.Windows]::FindWindow('Poe2PriceOxideOverlay', [IntPtr]::Zero)
    $owner = [uint32]0
    [void][Oxide.Windows]::GetWindowThreadProcessId($overlay, [ref]$owner)
    foreach ($process in $processes) {
        if ($process.Id -eq $owner) {
            [void][Oxide.Windows]::PostMessage($overlay, 16, [IntPtr]::Zero, [IntPtr]::Zero)
        } else {
            [void]$process.CloseMainWindow()
        }
    }
    foreach ($process in $processes) {
        if (!$process.WaitForExit(8000)) { throw 'Close Price Oxide and try again.' }
    }
    if (@(Get-AppProcesses).Count) { throw 'Price Oxide reopened during the update. Try again.' }
}

function Start-App {
    Start-Process -FilePath $exe -WorkingDirectory ([IO.Path]::GetDirectoryName($exe)) -PassThru
}

function Wait-ForSettings($process) {
    $deadline = [DateTime]::UtcNow.AddSeconds(25)
    do {
        $process.Refresh()
        if ($process.HasExited) { break }
        $window = $process.MainWindowHandle
        if ($window -ne [IntPtr]::Zero) {
            $class = [Text.StringBuilder]::new(256)
            [void][Oxide.Windows]::GetClassName($window, $class, $class.Capacity)
            if ($class.ToString() -eq '#32770') { break }
            if ($process.MainWindowTitle -eq 'Price Oxide' -and $process.Responding) { return }
        }
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $deadline)
    throw 'The new version did not open Settings.'
}

$exe = $env:PRICE_OXIDE_UPDATE_EXE
$lock = $null
$stage = $null
$backup = $null
$closed = $false
$swapped = $false
$ready = $false
try {
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($env:PRICE_OXIDE_UPDATE_LOCK))
    $lock = [IO.File]::Open($env:PRICE_OXIDE_UPDATE_LOCK, 'OpenOrCreate', 'ReadWrite', 'None')
    $native = @'
[System.Runtime.InteropServices.DllImport(@user32.dll@, CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern System.IntPtr FindWindow(string name, System.IntPtr title);
[System.Runtime.InteropServices.DllImport(@user32.dll@)]
public static extern uint GetWindowThreadProcessId(System.IntPtr hwnd, out uint pid);
[System.Runtime.InteropServices.DllImport(@user32.dll@)]
public static extern bool PostMessage(System.IntPtr hwnd, uint message, System.IntPtr w, System.IntPtr l);
[System.Runtime.InteropServices.DllImport(@user32.dll@, CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern int GetClassName(System.IntPtr hwnd, System.Text.StringBuilder name, int length);
'@
    Add-Type -Name Windows -Namespace Oxide -MemberDefinition ($native.Replace('@', [string][char]34))
    $stage = [IO.Path]::Combine([IO.Path]::GetDirectoryName($exe), 'price-oxide-update-' + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($stage)
    $download = [IO.Path]::Combine($stage, 'download.exe')
    $backup = [IO.Path]::Combine($stage, 'previous.exe')
    Invoke-WebRequest -Uri $env:PRICE_OXIDE_UPDATE_URL -UseBasicParsing -TimeoutSec 180 -OutFile $download
    if ((Get-Item -LiteralPath $download).Length -ne [long]$env:PRICE_OXIDE_UPDATE_SIZE -or
        (Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $env:PRICE_OXIDE_UPDATE_SHA256) {
        throw 'The downloaded file did not pass verification. The current version was not changed.'
    }

    $closed = $true
    Close-App
    [IO.File]::Move($exe, $backup)
    [IO.File]::Move($download, $exe)
    $swapped = $true
    $started = Start-App
    Wait-ForSettings $started
    $ready = $true
} catch {
    $message = $_.Exception.Message
    try {
        if ($swapped) {
            foreach ($process in @(Get-AppProcesses)) {
                $process.Kill()
                if (!$process.WaitForExit(8000)) { throw 'The new version is still running.' }
            }
            [IO.File]::Move($exe, $download)
        }
        if ($backup -and [IO.File]::Exists($backup)) {
            [IO.File]::Move($backup, $exe)
        }
        if ($closed -and [IO.File]::Exists($exe)) { [void](Start-App) }
    } catch {
        $message += [Environment]::NewLine + 'Cannot restart the previous version: ' + $_.Exception.Message
        if ($backup -and [IO.File]::Exists($backup)) {
            $message += [Environment]::NewLine + 'Previous executable: ' + $backup
        }
    }
    Add-Type -AssemblyName System.Windows.Forms
    [void][Windows.Forms.MessageBox]::Show($message, 'Price Oxide Update', 'OK', 'Error')
    exit 1
} finally {
    if ($stage -and ($ready -or ![IO.File]::Exists($backup))) {
        Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($lock) { $lock.Dispose() }
}
