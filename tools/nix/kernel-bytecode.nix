{ lib, python314 }:
payload: ''
  required=$(sed -n 's/^requires-python = "==\(.*\)\.\*"$/\1/p' "${payload}"/*/pyproject.toml)
  if [ "$required" != "${lib.versions.majorMinor python314.version}" ]; then
    echo "the kernel runtime requires Python $required, not ${lib.versions.majorMinor python314.version}: update tools/nix/kernel-bytecode.nix" >&2
    exit 1
  fi
  ${python314.interpreter} -m compileall -q --invalidation-mode unchecked-hash "${payload}"
''
