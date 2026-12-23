#!/bin/sh
# A throwaway OpenSSH server for tests/real_ssh.rs, run as root in WSL. Arguments: a folder with
# authorized_keys and password, and a port. It listens on 127.0.0.1 only, with two users that exist
# only inside its own mount namespace and have temporary homes: vtest, whose home has an awkward
# name, and vother, a second account that may not forward to Unix sockets. Nothing is installed and
# nothing of the system is changed. It runs until its input closes, then removes everything.
set -eu
input=$1
port=$2
d=$(mktemp -d /tmp/vanish-ssh-test.XXXXXX)
server=""
cleanup() {
  if [ -n "$server" ]; then
    kill "$server" 2>/dev/null || true
    # Only this test's users have these ids, so these are processes it started.
    pkill -KILL -U 4321,4322 2>/dev/null || true
  fi
  rm -rf "$d"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
if getent passwd 4321 4322 >/dev/null || pgrep -U 4321,4322 >/dev/null; then
  echo "user id 4321 or 4322 is in use; not running the test server here" >&2
  exit 1
fi
chmod 755 "$d"
cd "$d"
home="home o'dd [100%] ü"
mkdir -p lists/partial cache/archives/partial "$home" other
if [ -x /usr/sbin/sshd ]; then
  sshd=/usr/sbin/sshd
else
  # The distribution's own packages, unpacked here instead of installed.
  apt="-o Dir::State::Lists=$d/lists -o Dir::Cache=$d/cache -o Debug::NoLocking=1"
  apt-get $apt update >/dev/null 2>&1
  apt-get $apt download openssh-server libwrap0 >/dev/null 2>&1
  for package in *.deb; do dpkg -x "$package" root; done
  sshd=$d/root/usr/sbin/sshd
  export LD_LIBRARY_PATH="$d/root/usr/lib/x86_64-linux-gnu:$d/root/lib/x86_64-linux-gnu"
fi
ssh-keygen -q -t ed25519 -N '' -f hostkey
cp /etc/passwd passwd
cp /etc/group group
cp /etc/shadow shadow
chmod 600 shadow
echo "sshd:x:4320:65534::/run/sshd:/usr/sbin/nologin" >>passwd
echo "vtest:x:4321:4321::$d/$home:/bin/bash" >>passwd
echo "vtest:x:4321:" >>group
echo "vtest:$(openssl passwd -6 "$(cat "$input/password")"):20000:0:99999:7:::" >>shadow
echo "vother:x:4322:4322::$d/other:/bin/sh" >>passwd
echo "vother:x:4322:" >>group
echo "vother:*:20000:0:99999:7:::" >>shadow
cp "$input/authorized_keys" authorized_keys
chmod 644 authorized_keys
chown 4321:4321 "$home"
chown 4322:4322 other
cat >sshd_config <<EOF
Port $port
ListenAddress 127.0.0.1
HostKey $d/hostkey
AuthorizedKeysFile $d/authorized_keys
PidFile $d/sshd.pid
StrictModes no
UsePAM no
PubkeyAuthentication yes
PasswordAuthentication yes
KbdInteractiveAuthentication no
AllowUsers vtest vother
Match User vother
  AllowStreamLocalForwarding no
EOF
unshare --mount --propagation private sh -c '
  mount --bind "$1/passwd" /etc/passwd
  mount --bind "$1/group" /etc/group
  mount --bind "$1/shadow" /etc/shadow
  mount -t tmpfs tmpfs /run
  mkdir -m 755 /run/sshd
  exec "$2" -D -f "$1/sshd_config" -E "$1/sshd.log"
' sh "$d" "$sshd" </dev/null &
server=$!
i=0
until ss -H -ltn "sport = :$port" | grep -q .; do
  i=$((i + 1))
  if [ "$i" -gt 100 ] || ! kill -0 "$server" 2>/dev/null; then
    cat sshd.log >&2
    exit 1
  fi
  sleep 0.1
done
echo "ready $d $(cut -d' ' -f1,2 hostkey.pub)"
cat >/dev/null
