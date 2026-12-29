param(
    [Parameter(Mandatory)]
    [string]$BundleDir
)

# Run on a disposable Windows VM. Both old installers use the real product IDs.
$ErrorActionPreference = 'Stop'
$bundle = (Resolve-Path $BundleDir).Path
$setup = Get-Item "$bundle/inno/*-setup.exe"
$msi = Get-Item "$bundle/msi/*.msi"
$root = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$legacy = "$root\PSF Guard"
$inno = "$root\com.theatrus.psf-guard_is1"
$dir = "$env:RUNNER_TEMP\PSF Guard custom folder"
$programs = 'psf-guard.exe', 'psf-guard-cli.exe', 'psf-studio.exe', 'psf-studio-mcp.exe'
$installer = New-Object -ComObject WindowsInstaller.Installer
$upgradeCode = '{C780A2C9-5A8E-5F21-B219-669826F28E97}'

if ((Test-Path $legacy) -or (Test-Path $inno) -or $installer.RelatedProducts($upgradeCode).Count) {
    throw 'Run installer tests on a clean Windows VM.'
}

function Get-Fixture($Version, $Name, $Hash) {
    $file = "$env:RUNNER_TEMP\$Name"
    Invoke-WebRequest "https://github.com/theatrus/psf-guard/releases/download/v$Version/$Name" -OutFile $file
    if ((Get-FileHash $file).Hash -ne $Hash) { throw "Unexpected fixture hash for $Name." }
    return $file
}

function Run-Installer($File, $Arguments) {
    $p = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru -WindowStyle Hidden
    if (!$p.WaitForExit(180000)) { throw "Installer timed out. $File $Arguments" }
    if ($p.ExitCode -ne 0) { throw "$File returned $($p.ExitCode)." }
}

function Check-Programs($Location) {
    foreach ($name in $programs) {
        $expected = (Get-FileHash "$expanded\PFiles\PSF Guard\$name").Hash
        if ((Get-FileHash "$Location\$name").Hash -ne $expected) {
            throw "Installed $name differs from the packaged MSI."
        }
    }
}

$expanded = "$env:RUNNER_TEMP\expanded"
& "$PSScriptRoot/expand-windows-msi.ps1" -Package $msi.FullName -Destination $expanded
$silent = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
$desktop = [Environment]::GetFolderPath('Desktop')
$start = [Environment]::GetFolderPath('Programs')
$guardStart = "$start\PSF Guard.lnk"
$studioStart = "$start\PSF Guard\PSF Studio.lnk"
$guardDesktop = "$desktop\PSF Guard.lnk"
$studioDesktop = "$desktop\PSF Studio.lnk"
$shell = New-Object -ComObject WScript.Shell

function Check-Shortcut($Link, $Target) {
    if (!(Test-Path -LiteralPath $Link) -or $shell.CreateShortcut($Link).TargetPath -ne $Target) {
        throw "Expected $Link to open $Target."
    }
}

$protocol = 'HKCU:\Software\Classes\psf-studio\shell\open\command'

# Exercise the real NSIS registration and the passive Tauri updater flags.
$oldSetup = Get-Fixture '0.17.0' 'PSF-Guard-0.17.0-windows-x64-setup.exe' '8289614A636119D5868288366BB8CF9FEDC43D0A5561CFD7D6DEF8190ECF1654'
Run-Installer $oldSetup "/S /D=$dir"
if (!(Test-Path $legacy)) { throw 'NSIS fixture did not register.' }
Check-Shortcut $guardStart "$dir\psf-guard.exe"
Check-Shortcut $guardDesktop "$dir\psf-guard.exe"
# Silent NSIS installs create only the Guard desktop shortcut.
if (Test-Path $studioDesktop) { throw 'Expected only Guard on the desktop before migration.' }
Set-Content "$dir\keep.txt" 'user file'
Run-Installer $setup.FullName '/P /UPDATE'
if ((Test-Path $legacy) -or (Test-Path "$dir\uninstall.exe") -or !(Test-Path $inno)) {
    throw 'Expected only the Inno uninstall entry.'
}
Check-Programs $dir
Check-Shortcut $guardStart "$dir\psf-guard.exe"
Check-Shortcut $studioStart "$dir\psf-studio.exe"
Check-Shortcut $guardDesktop "$dir\psf-guard.exe"
if (Test-Path "$start\PSF Guard\PSF Guard.lnk") { throw 'Duplicate Guard Start menu shortcut.' }
if (Test-Path $studioDesktop) { throw 'Migration added an unwanted Studio desktop shortcut.' }
Run-Installer $setup.FullName "$silent /TASKS=desktopicon"
$path = (Get-ItemProperty HKCU:\Environment).Path -split ';'
if (@($path -eq $dir).Count -ne 1) { throw 'Expected exactly one CLI PATH entry.' }
if ((Get-Item $protocol).GetValue('') -ne """$dir\psf-studio.exe"" --open-link ""%1""") {
    throw 'Studio protocol registration is incorrect.'
}
foreach ($name in 'PSF Guard', 'PSF Studio') {
    if (!(Test-Path "$desktop\$name.lnk")) { throw "Missing $name desktop shortcut." }
}
Remove-Item -LiteralPath $guardDesktop
Run-Installer $setup.FullName '/P /UPDATE'
if (Test-Path $guardDesktop) { throw 'Update recreated a deleted Guard desktop shortcut.' }
Check-Shortcut $studioDesktop "$dir\psf-studio.exe"
Run-Installer "$dir\unins000.exe" $silent
foreach ($link in $guardStart, $studioStart, $studioDesktop) {
    if (Test-Path -LiteralPath $link) { throw "Uninstall left $link behind." }
}
if ((Test-Path $inno) -or (Test-Path $protocol) -or
    ((Get-ItemProperty HKCU:\Environment).Path -split ';') -contains $dir) {
    throw 'Uninstall left registration behind.'
}
if (!(Test-Path "$dir\keep.txt")) { throw 'Uninstall removed a user file.' }

# Use the matching sibling MSI so this check also works before publication.
$oldMsi = Get-Fixture '0.16.0' 'PSF.Guard_0.16.0_x64_en-US.msi' '1C3D9C1B6606D7C13C165C3F1320B6C156D6D2C22ADC827F799FAE06F62BA04C'
Run-Installer msiexec.exe "/i ""$oldMsi"" /quiet /norestart"
Copy-Item $msi.FullName (Join-Path $setup.DirectoryName $msi.Name.Replace(' ', '.'))
Run-Installer $setup.FullName '/P /UPDATE'
$products = $installer.RelatedProducts($upgradeCode)
if ($products.Count -ne 1 -or (Test-Path $inno)) { throw 'Expected only one MSI registration.' }
$product = $products.Item(0)
if ($installer.ProductInfo($product, 'VersionString') -eq '0.16.0') { throw 'MSI did not upgrade.' }
Check-Programs ($installer.ProductInfo($product, 'InstallLocation'))
Run-Installer msiexec.exe "/x $product /quiet /norestart"
