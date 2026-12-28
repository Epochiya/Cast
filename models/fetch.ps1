# Download the model files into this folder from their official repos, at pinned commits.
$ErrorActionPreference = 'Stop'
$dfn = 'https://github.com/Rikorose/DeepFilterNet/raw/7b14b895fe7fc42cab72b4a4c1e49c982bd6404b/models'
$dns = 'https://github.com/microsoft/DNS-Challenge/raw/785ab12275d5cf9341c5e946b0eee9f8825ece3b/DNSMOS/DNSMOS'
$hush = 'https://github.com/pulp-vision/Hush/raw/9f6414e91461a8f4bdf9840c0cdcdcb7da986339/deployment/models'
$dpdf = 'https://huggingface.co/Ceva-IP/DPDFNet/resolve/dd6818d00f50c836fed43a6243ebe49116de5964/onnx'
# local name = (url, size, SHA-256)
$files = [ordered]@{
    'DeepFilterNet3_ll_onnx.tar.gz' = @("$dfn/DeepFilterNet3_ll_onnx.tar.gz", 36359660, '5998e58e8ba0e09bb76986ef97b84afa065a571ef282d4a1222f341e3251cf3a')
    'DeepFilterNet3_onnx.tar.gz'    = @("$dfn/DeepFilterNet3_onnx.tar.gz", 7983136, 'c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616')
    'DNSMOS_sig_bak_ovr.onnx'       = @("$dns/sig_bak_ovr.onnx", 1157965, '269fbebdb513aa23cddfbb593542ecc540284a91849ac50516870e1ac78f6edd')
    'hush_16k_onnx.tar.gz'          = @("$hush/advanced_dfnet16k_model_best_onnx.tar.gz", 8558968, '45632ccaa82b71bb743d6caa7c78e983fe2f2790a3af7f6ec48e6ed7ba085df6')
    'dpdfnet2_48khz_hr.onnx'        = @("$dpdf/dpdfnet2_48khz_hr.onnx", 10493337, '7f0575a5cec0ba4ffd8f8bd657e06d007e4ccdd955d76faab922b9d3291dc14b')
}
foreach ($name in $files.Keys) {
    $url, $size, $expected = $files[$name]
    $dest = Join-Path $PSScriptRoot $name
    if ((Test-Path $dest) -and (Get-FileHash $dest -Algorithm SHA256).Hash -eq $expected) { Write-Host "have $name"; continue }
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
    $hash = (Get-FileHash $dest -Algorithm SHA256).Hash
    if ($hash -ne $expected) { Remove-Item $dest; throw "$name has SHA-256 $hash, expected $expected" }
}
