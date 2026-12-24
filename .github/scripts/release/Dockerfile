FROM buildpack-deps:jammy-curl@sha256:6326f638affaad95fcc68973d732ecee04d8746fd1529ec113e88c76be9b3ad0

LABEL org.opencontainers.image.source="https://github.com/gildrb/eukhe"
LABEL org.opencontainers.image.description="eukhe release build toolchain (Ubuntu 22.04, glibc 2.35)"

RUN <<'EOF'
set -euo pipefail
case "$(dpkg --print-architecture)" in
  amd64) base=http://archive.ubuntu.com/ubuntu security=http://security.ubuntu.com/ubuntu ;;
  *) base=http://ports.ubuntu.com/ubuntu-ports security=http://ports.ubuntu.com/ubuntu-ports ;;
esac
rm -f /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources
{
  echo "deb ${base} jammy main universe"
  echo "deb ${base} jammy-updates main universe"
  echo "deb ${security} jammy-security main universe"
} > /etc/apt/sources.list
apt-get -o Acquire::Retries=5 update --error-on=any
dpkg-query -W -f '${Package}\n' | sort > /tmp/before
apt-get -o Acquire::Retries=5 install -y --no-install-recommends build-essential clang python3 git binutils
mkdir -p /usr/share/eukhe-build
echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) ${base} ${security}" > /usr/share/eukhe-build/source
dpkg-query -W -f '${Package}\n' | sort | comm -13 /tmp/before - \
  | xargs dpkg-query -W -f '${Package}=${Version}\n' > /usr/share/eukhe-build/packages.txt
rm -rf /var/lib/apt/lists/* /tmp/before
EOF
