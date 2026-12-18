class CmpPro < Formula
  desc "Local Rust MCP cartridge engine, SQLite AST memory, and CNSA 2.0 PQ1 coding suite"
  homepage "https://codememoryprime.com"
  version "1.2.1"
  license :cannot_represent # Open-source core & 24 free cartridges: MIT; Pro tier unlocked via offline CMP-PQ1- key

  on_macos do
    on_arm do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.1/cmp-pro-darwin-arm64.tar.gz"
      sha256 "2485752aa61e2ad689ebbaeee091abeb27befdd7af887e2a4898f87ae1c14cac"
    end
    on_intel do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.1/cmp-pro-darwin-x86_64.tar.gz"
      sha256 "4399f8537930f42ebf0fe8871f72a436a9ff9cb1462236dd9d6289ff5025fed4"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.1/cmp-pro-linux-aarch64.tar.gz"
      sha256 "d1ff6da698bfacd0a00a7437d8a98c85ac850f74982a07b13a3124c7efd027dd"
    end
    on_intel do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.1/cmp-pro-linux-x86_64.tar.gz"
      sha256 "66ce33f069256b2b67fbea61d62d923bc1d3dcf5561b1cf5aabe1db5d13db5d1"
    end
  end

  def install
    %w[cmp-pro cmp-heartbeat cmp-worker cmp-sentry cmp-remote].each do |bin_name|
      bin.install bin_name if File.exist?(bin_name)
    end
    pkgshare.install "cartridges" if Dir.exist?("cartridges")
    (pkgshare/"data").install "data/grimoire_rom_snapshot.json" if File.exist?("data/grimoire_rom_snapshot.json")
  end

  def caveats
    <<~EOS
      Run a non-destructive inspection before editing any editor configs:
        cmp-pro setup --dry-run --json

      On first boot in `--operator` mode, `core.onboarding` auto-mounts so your LLM
      can scan hardware/IDE configs and convert raw MCP servers into cartridges.

      Store optional Pro hybrid PQ1 license keys at:
        ~/.cmp/license.key
    EOS
  end

  test do
    env = { "CMP_DB_PATH" => (testpath/"cmp_test.db").to_s }
    out = shell_output("#{env.map { |k, v| "#{k}=#{v}" }.join(" ")} #{bin}/cmp-pro doctor --json")
    assert_match "\"healthy\"", out
  end
end
