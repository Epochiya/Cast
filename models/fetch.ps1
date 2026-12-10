# Download the model files into this folder from their official repos, at pinned commits.
$ErrorActionPreference = 'Stop'
$dfn = 'https://github.com/Rikorose/DeepFilterNet/raw/7b14b895fe7fc42cab72b4a4c1e49c982bd6404b/models'
$dns = 'https://github.com/microsoft/DNS-Challenge/raw/785ab12275d5cf9341c5e946b0eee9f8825ece3b/DNSMOS/DNSMOS'
$hush = 'https://github.com/pulp-vision/Hush/raw/9f6414e91461a8f4bdf9840c0cdcdcb7da986339/deployment/models'
$dpdf = 'https://huggingface.co/Ceva-IP/DPDFNet/resolve/dd6818d00f50c836fed43a6243ebe49116de5964/onnx'
# local name = (url, expected size)
$files = [ordered]@{
    'DeepFilterNet3_ll_onnx.tar.gz' = @("$dfn/DeepFilterNet3_ll_onnx.tar.gz", 36359660)
    'DeepFilterNet3_onnx.tar.gz'    = @("$dfn/DeepFilterNet3_onnx.tar.gz", 7983136)
    'DNSMOS_sig_bak_ovr.onnx'       = @("$dns/sig_bak_ovr.onnx", 1157965)
    'hush_16k_onnx.tar.gz'          = @("$hush/advanced_dfnet16k_model_best_onnx.tar.gz", 8558968)
    'dpdfnet2_48khz_hr.onnx'        = @("$dpdf/dpdfnet2_48khz_hr.onnx", 10493337)
    'dpdfnet8_48khz_hr.onnx'        = @("$dpdf/dpdfnet8_48khz_hr.onnx", 14857107)
}
foreach ($name in $files.Keys) {
    $url, $expected = $files[$name]
    $dest = Join-Path $PSScriptRoot $name
    if ((Test-Path $dest) -and (Get-Item $dest).Length -eq $expected) { Write-Host "have $name"; continue }
    for ($try = 1; ; $try++) {
        Write-Host "fetching $name (try $try)"
        try {
            Invoke-WebRequest -Uri $url -OutFile $dest -UseBasicParsing
            break
        } catch {
            if ($try -ge 5) { throw }
            Write-Host "  failed: $($_.Exception.Message); retrying in $(5 * $try) s"
            Start-Sleep -Seconds (5 * $try)
        }
    }
    $size = (Get-Item $dest).Length
    if ($size -ne $expected) { throw "$name is $size bytes, expected $expected" }
}
