class Miao < Formula
  desc "Open-source Rust AI coding agent for the terminal with prompt-cache savings"
  homepage "https://mtty.dev/miao"
  version "0.5.51"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/mttydev/miao/releases/download/v#{version}/miao-darwin-arm64.zip"
      sha256 "70c5d5dccda848aebb4727e75acc892c79f1d4fefeb3f6787c750536a7cf9c5c"
    end

    on_intel do
      url "https://github.com/mttydev/miao/releases/download/v#{version}/miao-darwin-x64.zip"
      sha256 "7a44714e81e30115d5ccbc353eb233475e09e460335b320ebd16349f2dcb2f1c"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/mttydev/miao/releases/download/v#{version}/miao-linux-arm64.tar.gz"
      sha256 "b94a3b196aa6909fbc292f888942e9db58610e0538b4606cb303696c2c87f689"
    end

    on_intel do
      url "https://github.com/mttydev/miao/releases/download/v#{version}/miao-linux-x64.tar.gz"
      sha256 "46aafc8bfa5bef750917e480f8240f55c759fb2c125cdbc0aa17def3631ee054"
    end
  end

  def install
    bin.install "miao"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/miao --version")
  end
end
