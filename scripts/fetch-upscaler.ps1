# Mengunduh Real-ESRGAN dari rilis resminya dan menyusun folder "upscaler".
# Pemakaian: pwsh scripts/fetch-upscaler.ps1 -Destination target/release
param([Parameter(Mandatory)][string]$Destination)

$ErrorActionPreference = 'Stop'
$url = 'https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip'
$sha256 = 'ABC02804E17982A3BE33675E4D471E91EA374E65B70167ABC09E31ACB412802D'

$work = Join-Path ([IO.Path]::GetTempPath()) "realesrgan-$PID"
New-Item -ItemType Directory -Force $work | Out-Null
try {
    $zip = Join-Path $work 'realesrgan.zip'
    Invoke-WebRequest $url -OutFile $zip
    if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $sha256) {
        throw 'Hash unduhan tidak cocok.'
    }
    Expand-Archive $zip (Join-Path $work 'isi')

    $target = Join-Path $Destination 'upscaler'
    New-Item -ItemType Directory -Force (Join-Path $target 'models') | Out-Null
    foreach ($file in 'realesrgan-ncnn-vulkan.exe', 'vcomp140.dll') {
        Copy-Item (Join-Path $work "isi/$file") $target
    }
    foreach ($model in 'realesrgan-x4plus', 'realesrgan-x4plus-anime') {
        foreach ($ext in 'bin', 'param') {
            Copy-Item (Join-Path $work "isi/models/$model.$ext") (Join-Path $target 'models')
        }
    }
} finally {
    Remove-Item $work -Recurse -Force
}
