// Runs both setups with invented programs, an own home folder and a server that plays GitHub:
//   node --test setup/test.mjs
// Nothing is installed and nothing leaves this computer. windows.ps1 is tried on Windows, in Windows
// PowerShell and in PowerShell 7 where it is there. linux.sh runs on Linux and in Git Bash.
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";
import { packages } from "../app/scripts/release-files.mjs";
import { version as appVersion } from "../app/scripts/version.mjs";

const windows = process.platform === "win32";
const here = fileURLToPath(new URL(".", import.meta.url));
const installer = readFileSync(join(here, "../app/scripts/install.sh"), "utf8");
const root = mkdtempSync(join(tmpdir(), "vanish setup "));
const has = (program) => spawnSync(program, ["-c", "exit 0"]).status === 0;

// What GitHub has: a path without https://, and its content.
let web = new Map();
let asked = [];
const server = createServer((request, response) => {
  asked.push(request.url);
  const content = web.get(request.url.slice(1));
  response.writeHead(content === undefined ? 404 : 200).end(content);
});
let port;
before(async () => {
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  port = server.address().port;
});
after(() => {
  server.close();
  rmSync(root, { recursive: true, force: true });
});

let world;
let count = 0;
const at = (...parts) => join(world, ...parts);
const put = (path, text) => {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, text, { mode: 0o755 });
};
const log = () => (existsSync(at("state/log")) ? readFileSync(at("state/log"), "utf8") : "");
const is = (name) => existsSync(at("state", name));
const mark = (name) => put(at("state", name), "");
beforeEach(() => {
  world = join(root, String((count += 1)));
  for (const folder of ["state", "home", "programs", "later", "temp"]) mkdirSync(at(folder), { recursive: true });
  web = new Map();
  asked = [];
});

const RELEASES = "github.com/RusticStack/Vanish/releases";
const sumsPath = RELEASES + "/latest/download/SHA256SUMS";
function release(version, name, content, sum = createHash("sha256").update(content).digest("hex"), append = false) {
  const before = append ? web.get(sumsPath) : "0".repeat(64) + "  latest.json\n";
  web.set(sumsPath, before + sum + "  " + name + "\n");
  web.set(RELEASES + "/download/vanish-" + version + "/" + name, content);
}

const run = (program, args, env, input = "") =>
  new Promise((done, fail) => {
    const child = spawn(program, args, { env, cwd: world, windowsHide: true });
    let said = "";
    for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (text) => (said += text));
    child.on("error", fail).on("close", (code) => done({ code, said }));
    child.stdin.end(input);
  });

// ---- Linux

/** Every invented program is this one, under the name it was started with. @{ stands for the shell's own ${. */
const PROGRAM = `#!/bin/sh
me=@{0##*/}
case $me in uname | wget | curl) ;; *) echo "$me $*" >>"$STATE/log" ;; esac
case "$me $*" in
  "uname -s") echo Linux ;;
  "uname -m") echo "@{MACHINE:-x86_64}" ;;
  "uname -r") echo "@{KERNEL:-6.12.0-generic}" ;;
  "uname -n") echo box ;;
  "systemctl is-system-running") echo "@{SYSTEMD-running}" ;;
  "loginctl show-user"*) [ -e "$STATE/linger" ] && echo yes || echo no ;;
  "loginctl enable-linger"*) : >"$STATE/linger" ;;
  "apt-get install -y "*) shift 2; for name; do cp "$STATE/program" "$PROGRAMS/$name"; done ;;
  "tailscale status"*) [ -e "$STATE/signed-in" ] ;;
  "tailscale up") [ ! -e "$STATE/refuses" ] && : >"$STATE/signed-in" ;;
  "sudo "*) "$@" ;;
  curl* | wget*)
    for word; do
      case $word in
        https://*) url=http://127.0.0.1:$PORT/@{word#https://} ;;
        -*) ;;
        *) file=$word ;;
      esac
    done
    exec "$CURL" -fsS -o "$file" "$url"
    ;;
esac
`.replaceAll("@{", "${");
const VANISH = `#!/bin/sh
echo "vanish $*" >>"$STATE/log"
case "$*" in
  --version) cat "@{0%/*}/version" ;;
  "service status --json") echo '{"installed":true}' ;;
  "service restart") [ ! -e "$STATE/busy" ] || { echo "Agents work in 2 chats. Wait for them, or pass --force to end what they do." >&2; exit 1; } ;;
  "environment name") echo "box (the computer's own name)" ;;
esac
`.replaceAll("@{", "${");
// Only these of the real programs are found.
const TOOLS = "awk basename cat cp dirname env grep gzip head id ls mkdir mktemp mv readlink rm sed sha256sum sh sort tail tar".split(" ");

function linuxPackage(version, sum) {
  const folder = join(world, "package", version);
  const file = "Vanish-" + version + "-linux-x86_64.tar.gz";
  put(join(folder, "Vanish/install.sh"), installer);
  put(join(folder, "Vanish/dev.rusticstack.vanish.desktop"), "Exec=Vanish %u\n");
  put(join(folder, "Vanish/dev.rusticstack.vanish.png"), "");
  put(join(folder, "Vanish/Vanish"), "#!/bin/sh\nexit 0\n");
  put(join(folder, "Vanish/nsh/app.json"), "{}");
  for (const arch of ["x64", "arm64"]) {
    put(join(folder, "Vanish/server/linux-" + arch, "vanish"), VANISH);
    put(join(folder, "Vanish/server/linux-" + arch, "version"), version + "\n");
  }
  execFileSync("tar", ["-czf", file, "Vanish"], { cwd: folder });
  release(version, file, readFileSync(join(folder, file)), sum);
}

// Finish real Linux archives with tiny stand-ins for the built programs.
function splitLinuxPackage() {
  const { version } = appVersion();
  const names = packages("Vanish", version);
  const folder = at("out/Vanish");
  put(join(folder, "dev.rusticstack.vanish.desktop"), "Exec=Vanish %u\n");
  put(join(folder, "dev.rusticstack.vanish.png"), "");
  put(join(folder, "Vanish"), "#!/bin/sh\nexit 0\n");
  put(join(folder, "nsh/app.json"), "{}");
  for (const arch of Object.keys(names.servers)) {
    put(at("servers", arch, "vanish"), VANISH.replace('cat "${0%/*}/version"', `echo ${version}`));
    put(at("servers", arch, "claude.tar.zst"), `worker ${arch}`);
    put(at("servers", arch, "vanish-ssh-askpass"), "askpass");
  }
  execFileSync(process.execPath, [
    join(here, "../app/scripts/package.mjs"), "linux", "--finish", "--out", at("out"), "--linux", at("servers"),
  ], { cwd: world, env: { ...process.env, NSH: at("no-nsh") } });
  for (const file of [names.offline.linux, names.compact.linux, ...Object.values(names.servers)]) {
    release(version, file, readFileSync(at("out", file)), undefined, file !== names.offline.linux);
  }
  // What the old setup recognizes must remain the complete two-processor package.
  const old = web.get(sumsPath).split("\n").filter((line) => /  Vanish-.*-linux-x86_64\.tar\.gz$/.test(line));
  assert.equal(old.length, 1);
  assert.ok(old[0].endsWith(names.offline.linux));
  return names;
}

for (const shell of ["sh", "dash"].filter(has)) {
  // Its full path: the PATH below has only the tools the script may use.
  const found = execFileSync("sh", ["-c", 'command -v "$1"', "sh", shell], { encoding: "utf8" }).trim();
  const program = windows ? execFileSync("cygpath", ["-w", found], { encoding: "utf8" }).trim() : found;
  const posix = (path) => (windows ? execFileSync("cygpath", ["-u", path], { encoding: "utf8" }).trim() : path);
  const opt = (...parts) => at("home/.local/opt/Vanish", ...parts);
  const linux = async ({ options = [], answers = "y\n", env = {}, lacks = [], offline = false } = {}) => {
    put(at("state/program"), PROGRAM);
    const programs = "uname systemctl loginctl sudo apt-get wget curl git tailscale ldd".split(" ");
    for (const name of programs) if (!lacks.includes(name)) put(at("programs", name), PROGRAM);
    const real = (name) => execFileSync("sh", ["-c", "command -v " + name], { encoding: "utf8" }).trim();
    for (const name of TOOLS) {
      const fail = name === "mv" && env.REFUSE_SWAP ? 'case "$1" in */new) exit 1 ;; esac\n' : "";
      put(at("tools", name), `#!/bin/sh\n${fail}exec "${real(name)}" "$@"\n`);
    }
    put(at("answers"), answers ?? "");
    const script = readFileSync(join(here, "linux.sh"), "utf8")
      .replaceAll("/dev/tty", answers === null ? "/nowhere/tty" : '"$STATE/../answers"')
      .replaceAll("/usr/share/", '"$STATE"/share/');
    const state = posix(at("state"));
    // As curl | sh -s does it: the script is standard input.
    const own = Object.entries(process.env).filter(([name]) => !/^path$/i.test(name));
    return run(program, ["-s", "--", ...options], {
      ...Object.fromEntries(own),
      MSYS: "winsymlinks:lnk",
      HOME: posix(at("home")),
      STATE: state,
      PROGRAMS: posix(at("programs")),
      PORT: String(offline ? 1 : port),
      CURL: real("curl"),
      PATH: at("programs") + (windows ? ";" : ":") + at("tools"),
      XDG_DATA_HOME: "",
      SUDO_USER: "",
      TERM_PROGRAM: "",
      ...env,
    }, script);
  };
  const left = () => execFileSync("sh", ["-c", 'ls -A "$1"', "ls", posix(at("home"))], { encoding: "utf8" }).trim();
  const linuxTest = (name, work) => test(shell + ": " + name, work);

  if (process.platform === "linux" && process.arch === "x64") {
    for (const [machine, arch] of [["x86_64", "linux-x64"], ["aarch64", "linux-arm64"]]) {
      linuxTest(`the ${arch} service downloads only its own server`, async () => {
        const names = splitLinuxPackage();
        const result = await linux({ env: { MACHINE: machine } });
        assert.equal(result.code, 0, result.said);
        assert.ok(asked[1].endsWith("/" + names.servers[arch]), asked);
        assert.deepEqual(readdirSync(opt("server")), [arch]);
        assert.ok(existsSync(opt("licenses.json")) && existsSync(opt("install.sh")));
        assert.ok(!existsSync(opt("Vanish")) && !existsSync(opt("nsh")));
        assert.equal(readFileSync(opt("server", arch, "claude.tar.zst"), "utf8"), `worker ${arch}`);
      });
    }

    linuxTest("a desktop can switch between compact and offline without changing versions", async () => {
      const names = splitLinuxPackage();
      mark("share/xsessions/some.desktop");
      const result = await linux({ options: ["--compact"] });
      assert.equal(result.code, 0, result.said);
      assert.ok(asked[1].endsWith("/" + names.compact.linux));
      assert.ok(existsSync(opt("server/linux-x64/vanish")));
      assert.ok(!existsSync(opt("server/linux-arm64")));
      const index = readFileSync(opt("server/deployment"), "utf8");
      for (const arch of Object.keys(names.servers)) {
        const hash = (file) => createHash("sha256").update(readFileSync(at("servers", arch, file))).digest("hex");
        assert.ok(index.includes(`${appVersion().version} ${arch} ${hash("vanish")} ${hash("claude.tar.zst")}`));
      }
      const offline = await linux({ options: ["--offline"] });
      assert.equal(offline.code, 0, offline.said);
      assert.ok(asked.at(-1).endsWith("/" + names.offline.linux));
      assert.ok(existsSync(opt("server/linux-arm64/vanish")));
      assert.ok(!existsSync(opt("server/deployment")));
    });

    linuxTest("a missing processor is not replaced with the other one", async () => {
      const names = splitLinuxPackage();
      web.set(sumsPath, web.get(sumsPath).split("\n").filter((line) => !line.endsWith(names.servers["linux-arm64"])).join("\n"));
      const failed = await linux({ env: { MACHINE: "aarch64" } });
      assert.equal(failed.code, 1, failed.said);
      assert.match(failed.said, /This release lacks/);
      assert.equal(asked.length, 1);
      assert.equal(left(), "");
    });
  }

  linuxTest("a fresh server gets everything, and no app", async () => {
    linuxPackage("0.1.1");
    const { code, said } = await linux({ lacks: ["git", "curl", "tailscale"], options: ["--without-tailscale"] });
    assert.equal(code, 0, said);
    assert.match(said, /install git curl with the packages/);
    assert.match(said, /Vanish 0\.1\.1, only its server/);
    assert.match(log(), /sudo apt-get install -y git curl/);
    assert.ok(is("linger"));
    assert.match(log(), /vanish service install/);
    assert.ok(existsSync(opt("server/linux-x64/vanish")) && existsSync(opt("install.sh")));
    assert.ok(!existsSync(opt("Vanish")) && !existsSync(opt("nsh")));
    assert.equal(left(), ".local", "nothing else is left in the home folder");
  });

  linuxTest("Tailscale comes from its own installer", async () => {
    linuxPackage("0.1.1");
    web.set("tailscale.com/install.sh", 'cp "$STATE/program" "$PROGRAMS/tailscale"\n');
    const { code, said } = await linux({ lacks: ["tailscale"] });
    assert.equal(code, 0, said);
    assert.match(said, /install Tailscale with its own installer/);
    assert.match(said, /Still to do here: sudo tailscale up/);
  });

  linuxTest("a second run changes nothing and says how to go on", async () => {
    linuxPackage("0.1.1");
    await linux();
    mark("signed-in");
    asked = [];
    const { code, said } = await linux();
    assert.equal(code, 0, said);
    assert.match(said, /Vanish 0\.1\.1 is there and up to date/);
    assert.match(said, /turn on "box"/);
    assert.doesNotMatch(said, /Still to do/);
    assert.equal(asked.length, 1, asked.join());
  });

  linuxTest("an update waits for the agents, then replaces the old version", async () => {
    linuxPackage("0.1.1");
    await linux();
    linuxPackage("0.1.10");
    mark("busy");
    const waits = await linux();
    assert.equal(waits.code, 0, waits.said);
    assert.match(waits.said, /Vanish stays at 0\.1\.1: Agents work in 2 chats\.\n/);
    assert.equal(readFileSync(opt("server/linux-x64/version"), "utf8"), "0.1.1\n");
    assert.doesNotMatch(log(), /vanish stop/);
    rmSync(at("state/busy"));
    const { code, said } = await linux();
    assert.equal(code, 0, said);
    assert.equal(readFileSync(opt("server/linux-x64/version"), "utf8"), "0.1.10\n");
    // Never back to an older one.
    linuxPackage("0.1.9");
    assert.match((await linux()).said, /Vanish 0\.1\.10 is there and up to date/);
  });

  linuxTest("a computer with a desktop gets the app", async () => {
    linuxPackage("0.1.1");
    mark("share/xsessions/some.desktop");
    const { code, said } = await linux();
    assert.equal(code, 0, said);
    assert.ok(existsSync(opt("Vanish")));
    assert.ok(existsSync(at("home/.local/share/applications/dev.rusticstack.vanish.desktop")));
  });

  linuxTest("a failed final rename restores the old server", async () => {
    linuxPackage("0.1.1");
    const installed = await linux();
    assert.equal(installed.code, 0, installed.said);
    linuxPackage("0.1.2");
    const kept = await linux({ env: { REFUSE_SWAP: "yes" } });
    assert.equal(kept.code, 0, kept.said);
    assert.match(kept.said, /Vanish stays at 0\.1\.1/);
    assert.equal(readFileSync(opt("server/linux-x64/version"), "utf8"), "0.1.1\n");
    assert.deepEqual(readdirSync(at("home/.local/opt")), ["Vanish"]);
  });

  linuxTest("another file than the release's is not installed", async () => {
    linuxPackage("0.1.1");
    await linux();
    linuxPackage("0.1.2", "1".repeat(64));
    const kept = await linux();
    assert.match(kept.said, /Vanish stays at 0\.1\.1: What arrived is not the file of the release/);
    rmSync(at("home"), { recursive: true });
    mkdirSync(at("home"));
    const fresh = await linux();
    assert.equal(fresh.code, 1);
    assert.match(fresh.said, /Vanish was not installed\. What arrived is not the file/);
    assert.equal(left(), "");
  });

  linuxTest("what cannot work is said before anything changes", async () => {
    const refused = async (reason, choice) => {
      const { code, said } = await linux({ lacks: ["git"], ...choice });
      assert.equal(code, 1, said);
      assert.match(said, reason);
      assert.match(said, /Nothing was changed\./);
      assert.doesNotMatch(log(), /sudo|vanish/);
      assert.equal(left(), "");
    };
    await refused(/no release of Vanish yet/);
    linuxPackage("0.1.1");
    await refused(/GitHub cannot be reached/, { offline: true });
    await refused(/no program for this processor \(i686\)/, { env: { MACHINE: "i686" } });
    await refused(/runs on a Windows PC/, { env: { KERNEL: "6.6.87.2-microsoft-standard-WSL2" } });
    await refused(/systemd/, { env: { SYSTEMD: "offline" } });
    await refused(/a terminal of Vanish/, { env: { TERM_PROGRAM: "vanish" } });
    await refused(/Go on/, { answers: "n\n" });
    await refused(/--yes does it/, { answers: null });
    const { code, said } = await linux({ answers: null, options: ["--yes"], env: { MACHINE: "aarch64" } });
    assert.equal(code, 0, said);
    assert.ok(existsSync(opt("server/linux-arm64/vanish")));
  });
}

// ---- Windows

const EXE = String.raw`using System; using System.IO; using System.Linq;
class Program {
  static string State(string name) { return Path.Combine(Environment.GetEnvironmentVariable("STATE"), name); }
  static int Main(string[] args) {
    string self = System.Reflection.Assembly.GetExecutingAssembly().Location;
    string me = Path.GetFileNameWithoutExtension(self).ToLower(), line = me + " " + string.Join(" ", args);
    File.AppendAllText(State("log"), line + (me == "tailscale" && args[0] == "up" ? " redirected=" + Console.IsOutputRedirected : "") + "\n");
    if (me == "winget") {
      if (File.Exists(State("refuses"))) return 1;
      string name = line.Contains("Git.Git") ? "git.exe" : "tailscale.exe";
      File.Copy(self, Path.Combine(Environment.GetEnvironmentVariable("LATER"), name), true);
    } else if (me.EndsWith("-setup")) {
      if (File.Exists(State("setup-fails"))) return 7;
      string to = Path.Combine(Environment.GetEnvironmentVariable("LOCALAPPDATA"), "Programs", "Vanish", "server");
      Directory.CreateDirectory(to);
      File.Copy(self, Path.Combine(to, "vanish.exe"), true);
      File.WriteAllText(Path.Combine(to, "version"), me.Split('-')[1]);
      string index = Path.Combine(to, "deployment");
      if (me.StartsWith("vanishdesktop-")) File.WriteAllText(index, "compact");
      else File.Delete(index);
    } else if (me == "vanish") {
      if (line == "vanish --version") Console.WriteLine(File.ReadAllText(Path.Combine(Path.GetDirectoryName(self), "version")));
      if (line == "vanish environment name") Console.WriteLine("BOX (the computer's own name)");
      if (line == "vanish service restart" && File.Exists(State("busy"))) {
        Console.Error.WriteLine("Agents work in 2 chats. Wait for them, or pass --force to end what they do.");
        return 1;
      }
    } else if (line == "tailscale status") {
      if (!File.Exists(State("signed-in"))) { Console.Error.WriteLine("Logged out."); return 1; }
    } else if (line == "tailscale up") {
      if (File.Exists(State("refuses"))) return 1;
      File.WriteAllText(State("signed-in"), "");
    }
    return 0;
  }
}
`;
const exe = join(root, "invented.exe");
before(() => {
  if (!windows) return;
  writeFileSync(join(root, "invented.cs"), EXE);
  execFileSync(join(process.env.SystemRoot, "Microsoft.NET/Framework64/v4.0.30319/csc.exe"), ["/nologo", "/out:" + exe, join(root, "invented.cs")]);
});

for (const shell of windows ? ["powershell", "pwsh"].filter(has) : []) {
  const vanish = (...parts) => at("home/Programs/Vanish", ...parts);
  // answer: what the person types. Without one, standard input is no terminal.
  const pc = async ({ options, answer, has = ["winget"], env = {}, offline = false } = {}) => {
    for (const name of has) cpSync(exe, at("programs", name + ".exe"));
    let script = readFileSync(join(here, "windows.ps1"), "utf8");
    if (answer !== undefined) script = script.replaceAll("[Console]::IsInputRedirected", "$false");
    put(at("windows.ps1"), script);
    // Functions come before cmdlets of the same name: the web and the registry of this computer stay out.
    put(at("start.ps1"), `
function Invoke-WebRequest($Uri, $OutFile, [switch] $UseBasicParsing) {
  Microsoft.PowerShell.Utility\\Invoke-WebRequest ($Uri -replace '^https:/', 'http://127.0.0.1:${offline ? 1 : port}') -OutFile $OutFile -UseBasicParsing
}
function Get-ItemProperty {
  [CmdletBinding()] param($Path)
  if ($Path -like '*Uninstall*') { [pscustomobject] @{ DisplayName = 'Vanish'; InstallLocation = $env:CHOSEN } } else { @{ Path = $env:LATER } }
}
function Read-Host($Prompt) { Write-Host $Prompt; '${answer}' }
$text = Get-Content -Raw -LiteralPath '${at("windows.ps1")}'
${options ? `& ([scriptblock]::Create($text)) ${options}` : "$text | Invoke-Expression"}
`);
    const system = join(process.env.SystemRoot, "System32");
    const own = Object.entries(process.env).filter(([name]) => !/^(path|psmodulepath|program(files|w6432).*|(local)?appdata|temp|tmp|processor_archi.*)$/i.test(name));
    return run(shell === "pwsh" ? execFileSync("where.exe", ["pwsh"], { encoding: "utf8" }).split("\r\n")[0] : join(system, "WindowsPowerShell/v1.0/powershell.exe"),
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", `. '${at("start.ps1")}'`], {
      ...Object.fromEntries(own),
      Path: at("programs") + ";" + system,
      ProgramFiles: at("files"),
      LOCALAPPDATA: at("home"),
      TEMP: at("temp"),
      PROCESSOR_ARCHITECTURE: "AMD64",
      TERM_PROGRAM: "",
      STATE: at("state"),
      LATER: at("later"),
      ...env,
    });
  };
  const offer = (version, sum) => release(version, "Vanish-" + version + "-setup.exe", readFileSync(exe), sum);
  const windowsTest = (name, work) => test(shell + ": " + name, work);

  windowsTest("compact is opt-in and upgrades keep the chosen package", async () => {
    const both = (version) => {
      offer(version);
      release(version, packages("Vanish", version).compact.setup, readFileSync(exe), undefined, true);
    };
    both("0.1.1");
    const installed = await pc({ options: "-Yes -Compact" });
    assert.equal(installed.code, 0, installed.said);
    assert.ok(existsSync(vanish("server/deployment")));
    both("0.2.0");
    const upgraded = await pc({ options: "-Yes" });
    assert.equal(upgraded.code, 0, upgraded.said);
    assert.ok(asked.at(-1).endsWith("/VanishDesktop-0.2.0-setup.exe"));
    const offline = await pc({ options: "-Yes -Offline" });
    assert.equal(offline.code, 0, offline.said);
    assert.ok(asked.at(-1).endsWith("/Vanish-0.2.0-setup.exe"));
    assert.ok(!existsSync(vanish("server/deployment")));
  });

  windowsTest("a fresh PC gets everything", async () => {
    offer("0.1.1");
    const { code, said } = await pc({ answer: "" });
    assert.equal(code, 0, said);
    assert.match(said, /install Git and Tailscale with winget/);
    assert.match(log(), /winget install --exact --id Git\.Git --source winget\n/);
    assert.match(log(), /vanish-0\.1\.1-setup \/SILENT \/SUPPRESSMSGBOXES \/NORESTART\n/);
    assert.match(log(), /vanish service install\n/);
    assert.match(log(), /tailscale up/);
    assert.match(said, /turn on "BOX"/);
    assert.deepEqual(readdirSync(at("temp")), []);
  });

  windowsTest("a second run changes nothing", async () => {
    offer("0.1.1");
    await pc({ options: "-Yes" });
    mark("signed-in");
    rmSync(at("state/log"));
    asked = [];
    const { code, said } = await pc({ options: "-Yes", has: ["winget", "git", "tailscale"] });
    assert.equal(code, 0, said);
    assert.match(said, /Vanish 0\.1\.1 is there and up to date/);
    assert.doesNotMatch(said, /Still to do/);
    assert.doesNotMatch(log(), /winget|setup|tailscale up/);
    assert.equal(asked.length, 1);
  });

  windowsTest("an update waits for the agents, then replaces the old version", async () => {
    offer("0.1.1");
    await pc({ options: "-Yes -WithoutTailscale" });
    offer("0.1.10");
    mark("busy");
    const waits = await pc({ options: "-Yes -WithoutTailscale" });
    assert.equal(waits.code, 0, waits.said);
    assert.match(waits.said, /Vanish stays at 0\.1\.1: Agents work in 2 chats\.\r?\n/);
    assert.equal(readFileSync(vanish("server/version"), "utf8"), "0.1.1");
    rmSync(at("state/busy"));
    const { code, said } = await pc({ options: "-Yes -WithoutTailscale" });
    assert.equal(code, 0, said);
    assert.equal(readFileSync(vanish("server/version"), "utf8"), "0.1.10");
    assert.doesNotMatch(log(), /tailscale/);
  });

  windowsTest("the folder that was chosen in the installer is found", async () => {
    offer("0.1.1");
    put(at("another place/server/version"), "0.1.1");
    cpSync(exe, at("another place/server/vanish.exe"));
    const { code, said } = await pc({ options: "-Yes", env: { CHOSEN: at("another place") + "\\" } });
    assert.equal(code, 0, said);
    assert.match(said, /Vanish 0\.1\.1 is there and up to date/);
  });

  windowsTest("a refused sign-in is left for later", async () => {
    offer("0.1.1");
    await pc({ options: "-Yes" });
    mark("refuses");
    const { code, said } = await pc({ answer: "y", has: ["winget", "git", "tailscale"] });
    assert.equal(code, 0, said);
    assert.match(said, /Still to do here: tailscale up/);
  });

  windowsTest("what cannot work is said before anything changes", async () => {
    const refused = async (reason, choice) => {
      const { code, said } = await pc({ options: "-Yes", ...choice });
      assert.equal(code, choice?.answer || choice?.options === "" ? 0 : 1, said);
      assert.match(said.replaceAll(/\r?\n/g, " "), reason);
      assert.match(said, /Nothing was changed\./);
      assert.equal(log(), "");
    };
    await refused(/no release of Vanish yet/);
    offer("0.1.1");
    await refused(/GitHub cannot be reached/, { offline: true });
    await refused(/x64 only, and this is ARM64/, { env: { PROCESSOR_ARCHITECTURE: "ARM64" } });
    await refused(/a terminal of Vanish/, { env: { TERM_PROGRAM: "vanish" } });
    await refused(/Go on\?/, { answer: "n", options: undefined });
    await refused(/-Yes does it/, { options: "" });
  });

  windowsTest("another file than the release's is not installed", async () => {
    offer("0.1.1", "1".repeat(64));
    const { code, said } = await pc({ options: "-Yes" });
    assert.equal(code, 1);
    assert.match(said, /Vanish was not installed\. What arrived is not the file of the release/);
    assert.ok(!existsSync(vanish()));
    offer("0.1.1");
    mark("setup-fails");
    assert.match((await pc({ options: "-Yes" })).said, /Its installer ended with code 7/);
  });
}
