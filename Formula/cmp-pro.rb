class CmpPro < Formula
  desc "Local Rust MCP cartridge engine, SQLite AST memory, and CNSA 2.0 PQ1 coding suite"
  homepage "https://codememoryprime.com"
  version "1.2.0"
  license :cannot_represent # Open-source core & 24 free cartridges: MIT; Pro tier unlocked via offline CMP-PQ1- key

  on_macos do
    on_arm do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.0/cmp-pro-darwin-arm64.tar.gz"
      sha256 "467d7c4e5fbbd708a5178ec427271bff43203a218e64636f14e68e82bf64a573"
    end
    on_intel do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.0/cmp-pro-darwin-x86_64.tar.gz"
      sha256 "3afc97a08b7bfc2f6ddb06e936623956289474df0891e19438c7219ab0b59360"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.0/cmp-pro-linux-aarch64.tar.gz"
      sha256 "de48d3681568b996ece0720017344b42ad5242686f9aad4943b2c167f6e96a85"
    end
    on_intel do
      url "https://github.com/kichikubeihei/CodeMemoryPrime/releases/download/v1.2.0/cmp-pro-linux-x86_64.tar.gz"
      sha256 "5e16b995c4777562383aedac2bb1e5d21579b4f72fd3885e0c9306d9426e1cf1"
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
