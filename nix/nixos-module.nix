self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.eukhe;
in
{
  options.programs.eukhe = {
    enable = lib.mkEnableOption "the Eukhe agent harness for every user";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "eukhe.packages.\${system}.default";
      description = "The eukhe package to install system-wide.";
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];
    programs.nix-ld.enable = lib.mkDefault true;
  };
}
