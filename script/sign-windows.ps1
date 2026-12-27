param(
  [Parameter(ValueFromRemainingArguments = $true)]
  [string[]] $Path
)

$ErrorActionPreference = "Stop"

if (-not $Path -or $Path.Count -eq 0) {
  throw "At least one path is required"
}

if ($env:GITHUB_ACTIONS -ne "true") {
  Write-Host "Skipping Windows signing because this is not running on GitHub Actions"
  exit 0
}

$files = @($Path | ForEach-Object { Resolve-Path $_ -ErrorAction SilentlyContinue } | Select-Object -ExpandProperty Path -Unique)

if (-not $files -or $files.Count -eq 0) {
  throw "No files matched the requested paths"
}

$vars = @{
  endpoint = $env:AZURE_TRUSTED_SIGNING_ENDPOINT
  account = $env:AZURE_TRUSTED_SIGNING_ACCOUNT_NAME
  profile = $env:AZURE_TRUSTED_SIGNING_CERTIFICATE_PROFILE
}

if (-not ($vars.Values | Where-Object { -not $_ })) {
  $moduleVersion = "0.5.8"
  $module = Get-Module -ListAvailable -Name TrustedSigning | Where-Object { $_.Version -eq [version] $moduleVersion }

  if (-not $module) {
    try {
      Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Force -Scope CurrentUser | Out-Null
    }
    catch {
      Write-Host "NuGet package provider install skipped: $($_.Exception.Message)"
    }

    Install-Module -Name TrustedSigning -RequiredVersion $moduleVersion -Force -Repository PSGallery -Scope CurrentUser
  }

  Import-Module TrustedSigning -RequiredVersion $moduleVersion -Force

  $params = @{
    Endpoint                         = $vars.endpoint
    CodeSigningAccountName           = $vars.account
    CertificateProfileName           = $vars.profile
    Files                            = ($files -join ",")
    FileDigest                       = "SHA256"
    TimestampDigest                  = "SHA256"
    TimestampRfc3161                 = "http://timestamp.acs.microsoft.com"
    ExcludeEnvironmentCredential     = $true
    ExcludeWorkloadIdentityCredential = $true
    ExcludeManagedIdentityCredential = $true
    ExcludeSharedTokenCacheCredential = $true
    ExcludeVisualStudioCredential    = $true
    ExcludeVisualStudioCodeCredential = $true
    ExcludeAzureCliCredential        = $false
    ExcludeAzurePowerShellCredential = $true
    ExcludeAzureDeveloperCliCredential = $true
    ExcludeInteractiveBrowserCredential = $true
  }

  Invoke-TrustedSigning @params
  exit 0
}

if ($env:WINDOWS_CERT_PFX_BASE64) {
  $signtool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty FullName
  if (-not $signtool) {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { $signtool = $cmd.Source }
  }
  if (-not $signtool) {
    throw "WINDOWS_CERT_PFX_BASE64 is configured but signtool.exe was not found"
  }

  $pfxPath = Join-Path ([System.IO.Path]::GetTempPath()) ("miao-codesign-" + [System.Guid]::NewGuid().ToString("N") + ".pfx")
  try {
    [System.IO.File]::WriteAllBytes($pfxPath, [System.Convert]::FromBase64String($env:WINDOWS_CERT_PFX_BASE64))
    foreach ($file in $files) {
      $args = @("sign", "/fd", "SHA256", "/tr", "http://timestamp.digicert.com", "/td", "SHA256", "/f", $pfxPath)
      if ($env:WINDOWS_CERT_PASSWORD) {
        $args += @("/p", $env:WINDOWS_CERT_PASSWORD)
      }
      $args += $file
      & $signtool @args
      if ($LASTEXITCODE -ne 0) {
        throw "signtool failed for $file with exit code $LASTEXITCODE"
      }
    }
  }
  finally {
    if (Test-Path $pfxPath) {
      Remove-Item -Force $pfxPath -ErrorAction SilentlyContinue
    }
  }
  exit 0
}

Write-Host "Skipping Windows signing because neither Azure Artifact Signing nor WINDOWS_CERT_PFX_BASE64 is configured"
exit 0
