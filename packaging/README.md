# Package Manager Manifests

Ready-to-publish distribution manifests for `miao` CLI and `MiaoDesktop`.

## Updating after a GitHub Release

After publishing tag `vX.Y.Z` to `mttydev/miao`, refresh all SHA-256 checksums and versions automatically:

```bash
bun script/update-package-manifests.ts X.Y.Z
```

## Homebrew (`mttydev/homebrew-tap`)

Copy `packaging/homebrew/Formula/miao.rb` and `packaging/homebrew/Casks/miao-desktop.rb` into the `mttydev/homebrew-tap` repository so macOS and Linux users can install with:

```bash
brew install mttydev/tap/miao
brew install --cask mttydev/tap/miao-desktop
```

## Winget (`microsoft/winget-pkgs`)

Validate and submit the manifests under `packaging/winget/`:

```powershell
winget validate packaging/winget/mttydev.MiaoDesktop.yaml
winget validate packaging/winget/mttydev.miao.yaml
```

Once accepted into `microsoft/winget-pkgs`, Windows users can install with:

```powershell
winget install mttydev.MiaoDesktop
winget install mttydev.miao
```
