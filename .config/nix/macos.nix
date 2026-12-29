{ pkgs, ... }:
{
  # Keep the Darwin compiler wrapper and SDK together for native crates.
  packages = [ pkgs.apple-sdk ];
  shellHook = "";
}
