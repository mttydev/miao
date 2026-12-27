import path from "path"

const REPO_ROOT = path.resolve(import.meta.dir, "..")
const REPO_SLUG = "mttydev/miao"

const ASSETS = [
  "miao-darwin-arm64.zip",
  "miao-darwin-x64.zip",
  "miao-linux-arm64.tar.gz",
  "miao-linux-x64.tar.gz",
  "miao-windows-x64.zip",
  "miao-desktop-macos-arm64.dmg",
  "miao-desktop-macos-x64.dmg",
  "miao-desktop-windows-x64-setup.exe",
] as const

type AssetName = (typeof ASSETS)[number]

async function fetchSha256(version: string, asset: AssetName): Promise<string> {
  const url = `https://github.com/${REPO_SLUG}/releases/download/v${version}/${asset}.sha256`
  const res = await fetch(url)
  if (!res.ok) throw new Error(`Failed to fetch ${url}: HTTP ${res.status}`)
  const text = (await res.text()).trim()
  const hash = text.split(/\s+/)[0]
  if (!/^[a-fA-F0-9]{64}$/.test(hash)) {
    throw new Error(`Unexpected sha256 payload for ${asset}: ${text}`)
  }
  return hash.toLowerCase()
}

async function resolveVersion(): Promise<string> {
  const arg = process.argv[2]?.replace(/^v/, "").trim()
  if (arg) return arg
  const pkg = (await Bun.file(path.join(REPO_ROOT, "package.json")).json()) as { version: string }
  return pkg.version
}

const version = await resolveVersion()
const entries = await Promise.all(ASSETS.map(async (asset) => [asset, await fetchSha256(version, asset)] as const))
const hashes = Object.fromEntries(entries) as Record<AssetName, string>

const cask = `cask "miao-desktop" do
  arch arm: "arm64", intel: "x64"

  version "${version}"
  sha256 arm:   "${hashes["miao-desktop-macos-arm64.dmg"]}",
         intel: "${hashes["miao-desktop-macos-x64.dmg"]}"

  url "https://github.com/${REPO_SLUG}/releases/download/v#{version}/miao-desktop-macos-#{arch}.dmg"
  name "MiaoDesktop"
  desc "Native Rust-powered AI coding desktop studio with prompt-cache savings and Git workflow"
  homepage "https://mtty.dev/miao"

  livecheck do
    url :url
    strategy :github_latest
  end

  app "miao.app"

  zap trash: [
    "~/Library/Application Support/com.mttydev.miao.desktop",
    "~/Library/Caches/com.mttydev.miao.desktop",
    "~/Library/Preferences/com.mttydev.miao.desktop.plist",
    "~/Library/Saved Application State/com.mttydev.miao.desktop.savedState",
  ]
end
`

const formula = `class Miao < Formula
  desc "Open-source Rust AI coding agent for the terminal with prompt-cache savings"
  homepage "https://mtty.dev/miao"
  version "${version}"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/${REPO_SLUG}/releases/download/v#{version}/miao-darwin-arm64.zip"
      sha256 "${hashes["miao-darwin-arm64.zip"]}"
    end

    on_intel do
      url "https://github.com/${REPO_SLUG}/releases/download/v#{version}/miao-darwin-x64.zip"
      sha256 "${hashes["miao-darwin-x64.zip"]}"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/${REPO_SLUG}/releases/download/v#{version}/miao-linux-arm64.tar.gz"
      sha256 "${hashes["miao-linux-arm64.tar.gz"]}"
    end

    on_intel do
      url "https://github.com/${REPO_SLUG}/releases/download/v#{version}/miao-linux-x64.tar.gz"
      sha256 "${hashes["miao-linux-x64.tar.gz"]}"
    end
  end

  def install
    bin.install "miao"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/miao --version")
  end
end
`

const wingetDesktop = `# yaml-language-server: $schema=https://aka.ms/winget-manifest.singleton.1.6.0.schema.json
PackageIdentifier: mttydev.MiaoDesktop
PackageVersion: ${version}
PackageLocale: en-US
Publisher: mttydev
PublisherUrl: https://mtty.dev
PublisherSupportUrl: https://github.com/${REPO_SLUG}/issues
PackageName: MiaoDesktop
PackageUrl: https://mtty.dev/desktop
License: MIT
LicenseUrl: https://github.com/${REPO_SLUG}/blob/main/LICENSE
ShortDescription: Native Rust-powered AI coding desktop studio with prompt-cache savings and Git workflow
Moniker: miao-desktop
Tags:
  - ai
  - coding-agent
  - developer-tools
  - desktop
  - rust
ReleaseNotesUrl: https://github.com/${REPO_SLUG}/releases/tag/v${version}
Installers:
  - Architecture: x64
    InstallerType: nullsoft
    InstallerUrl: https://github.com/${REPO_SLUG}/releases/download/v${version}/miao-desktop-windows-x64-setup.exe
    InstallerSha256: ${hashes["miao-desktop-windows-x64-setup.exe"].toUpperCase()}
ManifestType: singleton
ManifestVersion: 1.6.0
`

const wingetCli = `# yaml-language-server: $schema=https://aka.ms/winget-manifest.singleton.1.6.0.schema.json
PackageIdentifier: mttydev.miao
PackageVersion: ${version}
PackageLocale: en-US
Publisher: mttydev
PublisherUrl: https://mtty.dev
PublisherSupportUrl: https://github.com/${REPO_SLUG}/issues
PackageName: miao
PackageUrl: https://mtty.dev/miao
License: MIT
LicenseUrl: https://github.com/${REPO_SLUG}/blob/main/LICENSE
ShortDescription: Open-source Rust AI coding agent for the terminal with prompt-cache savings
Moniker: miao
Tags:
  - ai
  - cli
  - coding-agent
  - developer-tools
  - rust
ReleaseNotesUrl: https://github.com/${REPO_SLUG}/releases/tag/v${version}
Installers:
  - Architecture: x64
    InstallerType: zip
    NestedInstallerType: portable
    NestedInstallerFiles:
      - RelativeFilePath: miao.exe
        PortableCommandAlias: miao
    InstallerUrl: https://github.com/${REPO_SLUG}/releases/download/v${version}/miao-windows-x64.zip
    InstallerSha256: ${hashes["miao-windows-x64.zip"].toUpperCase()}
ManifestType: singleton
ManifestVersion: 1.6.0
`

await Promise.all([
  Bun.write(path.join(REPO_ROOT, "packaging/homebrew/Casks/miao-desktop.rb"), cask),
  Bun.write(path.join(REPO_ROOT, "packaging/homebrew/Formula/miao.rb"), formula),
  Bun.write(path.join(REPO_ROOT, "packaging/winget/mttydev.MiaoDesktop.yaml"), wingetDesktop),
  Bun.write(path.join(REPO_ROOT, "packaging/winget/mttydev.miao.yaml"), wingetCli),
])

console.log(`Updated Homebrew and Winget manifests for v${version}`)
