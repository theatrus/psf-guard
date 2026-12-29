param(
    [string]$BundleDir = "$PSScriptRoot/../target/release/bundle",
    [string]$Compiler,
    [string]$Repository = 'theatrus/psf-guard'
)

$ErrorActionPreference = 'Stop'
$bundle = (Resolve-Path -LiteralPath $BundleDir).Path
$version = (Get-Content "$PSScriptRoot/../tauri.conf.json" -Raw | ConvertFrom-Json).version
$msi = @(Get-ChildItem "$bundle/msi" -Filter '*.msi' -File)
if ($msi.Count -ne 1) { throw 'Expected exactly one Windows MSI. Clean the bundle directory and rebuild.' }
$msi = $msi[0]

# Keep the same upgrade family as the published x64 MSI.
$installer = New-Object -ComObject WindowsInstaller.Installer
$db = $installer.OpenDatabase($msi.FullName, 0)
$view = $db.OpenView("SELECT Value FROM Property WHERE Property = 'UpgradeCode'")
$view.Execute()
$upgradeCode = $view.Fetch().StringData(1)
$view.Close()
if ($upgradeCode -ne '{C780A2C9-5A8E-5F21-B219-669826F28E97}') {
    throw "Unexpected PSF Guard MSI upgrade code $upgradeCode."
}

$out = "$bundle/inno"
$payload = "$out/payload"
if (Test-Path $out) { Remove-Item -LiteralPath $out -Recurse -Force }
New-Item -ItemType Directory -Path $payload | Out-Null

if (!$Compiler) {
    $inno = '7.1.1'
    $bootstrap = "$out/innosetup-$inno-x64.exe"
    $tag = $inno.Replace('.', '_')
    Invoke-WebRequest "https://github.com/jrsoftware/issrc/releases/download/is-$tag/innosetup-$inno-x64.exe" -OutFile $bootstrap
    if ((Get-FileHash $bootstrap).Hash -ne '8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0') {
        throw 'Inno Setup compiler hash mismatch.'
    }
    $options = "/PORTABLE=1 /CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /NOICONS /DIR=""$out\compiler"""
    $process = Start-Process $bootstrap -ArgumentList $options -Wait -PassThru -WindowStyle Hidden
    if ($process.ExitCode) { throw "Inno Setup installation failed with exit code $($process.ExitCode)." }
    $Compiler = "$out/compiler/ISCC.exe"
}

# Tauri patches the main EXE before signing. Use the packaged bytes for both installers.
& "$PSScriptRoot/expand-windows-msi.ps1" -Package $msi.FullName -Destination "$out/expanded"
foreach ($name in 'psf-guard.exe', 'psf-guard-cli.exe', 'psf-studio.exe', 'psf-studio-mcp.exe') {
    $file = @(Get-ChildItem "$out/expanded" -Filter $name -File -Recurse)
    if ($file.Count -ne 1) { throw "Expected exactly one $name in the MSI." }
    Copy-Item -LiteralPath $file[0].FullName -Destination $payload
}
$webview = "$payload/MicrosoftEdgeWebview2Setup.exe"
Invoke-WebRequest 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $webview
$signature = Get-AuthenticodeSignature $webview
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '^CN=Microsoft Corporation,') {
    throw 'Could not verify the Microsoft Edge WebView2 bootstrapper.'
}

# GitHub replaces spaces in uploaded MSI names with dots.
$asset = $msi.Name.Replace(' ', '.')
$hash = (Get-FileHash $msi.FullName).Hash
$defines = @(
    "/DVersion=$version", "/DPayload=$payload", "/DMsiName=$asset",
    "/DMsiUrl=https://github.com/$Repository/releases/download/v$version/$asset",
    "/DMsiHash=$hash", "/DMsiUpgradeCode=$upgradeCode"
)
& $Compiler /Q "/O$out" @defines "$PSScriptRoot/../packaging/windows/setup.iss"
if ($LASTEXITCODE) { throw "Inno Setup compilation failed with exit code $LASTEXITCODE." }
