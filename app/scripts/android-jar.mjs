// Compiles app/android/java into the jar that nsh.json packages; package-android.mjs does it by itself.
// Needs ANDROID_HOME and a JDK of 17 or newer on JAVA_HOME.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const android = join(dirname(fileURLToPath(import.meta.url)), "../android");
const jarFile = join(android, "vanish-keepalive.jar");
const stampFile = join(android, "../.nsh/vanish-keepalive.stamp");
const jdk = (program, args) => execFileSync(process.env.JAVA_HOME ? join(process.env.JAVA_HOME, "bin", program) : program, args, { stdio: "inherit" });
// Compiling one service ends before HotSpot's more expensive optimizations pay off.
function javacOptions() {
  if (!process.env.JAVA_HOME) return [];
  try {
    const release = readFileSync(join(process.env.JAVA_HOME, "release"), "utf8");
    if (/^JVM_VARIANT="Hotspot"$/im.test(release)) return ["-J-XX:TieredStopAtLevel=1"];
  } catch {
    // The JDK can still compile without its release file.
  }
  return [];
}

function hashFile(hash, path) {
  const fd = openSync(path, "r");
  const chunk = Buffer.allocUnsafe(1 << 20);
  try {
    let read;
    while ((read = readSync(fd, chunk, 0, chunk.length, null)) > 0) hash.update(chunk.subarray(0, read));
  } finally {
    closeSync(fd);
  }
}

function sha256File(path) {
  const hash = createHash("sha256");
  hashFile(hash, path);
  return hash.digest("hex");
}

function jdkRelease() {
  const exe = process.platform === "win32" ? "javac.exe" : "javac";
  const javac = process.env.JAVA_HOME
    ? join(process.env.JAVA_HOME, "bin", exe)
    : (process.env.PATH ?? "").split(delimiter).map((dir) => join(dir, exe)).find(existsSync);
  if (!javac) return null;
  try {
    return readFileSync(join(dirname(javac), "..", "release"));
  } catch {
    return null;
  }
}

function build() {
  const platforms = join(process.env.ANDROID_HOME, "platforms");
  const newest = readdirSync(platforms).sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
  const androidJar = join(platforms, newest, "android.jar");
  // Compile against the same NshView that the packaged app supplies. Never bundle a second copy.
  const manifest = join(android, "../ext/vanish-native/Cargo.toml");
  const { packages } = JSON.parse(execFileSync("cargo", [
    "metadata", "--locked", "--format-version", "1", "--filter-platform", "aarch64-linux-android", "--manifest-path", manifest,
  ], { encoding: "utf8", maxBuffer: 32 << 20 }));
  const nsh = packages.find((pkg) => pkg.name === "nsh-platform-android");
  const sourcePath = join(dirname(nsh.manifest_path), "java");
  const javaDir = join(android, "java");
  const sourceRel = readdirSync(javaDir, { recursive: true }).filter((file) => file.endsWith(".java")).sort();
  const sources = sourceRel.map((file) => join(javaDir, file));
  const options = [...javacOptions(), "--release", "11", "-Xlint:all", "-Werror", "-sourcepath", sourcePath, "-implicit:none"];

  const release = jdkRelease();
  let inputHash = null;
  if (release) {
    const hash = createHash("sha256");
    hash.update(JSON.stringify([newest, options])).update("\0");
    hash.update(release).update("\0");
    hashFile(hash, androidJar);
    hash.update("\0");
    for (let i = 0; i < sourceRel.length; i++) {
      const bytes = readFileSync(sources[i]);
      hash.update(sourceRel[i].replaceAll("\\", "/")).update("\0").update(String(bytes.length)).update("\0").update(bytes).update("\0");
    }
    inputHash = hash.digest("hex");
    if (existsSync(jarFile) && existsSync(stampFile)) {
      try {
        const stamp = JSON.parse(readFileSync(stampFile, "utf8"));
        if (stamp.inputHash === inputHash && stamp.jarHash === sha256File(jarFile)) return;
      } catch {
        // Rebuild when the stamp cannot be read or parsed.
      }
    }
  }

  const classes = mkdtempSync(join(tmpdir(), "vanish-jar-"));
  const nextJar = `${jarFile}.tmp-${process.pid}`;
  try {
    jdk("javac", [...options, "-classpath", androidJar, "-d", classes, ...sources]);
    jdk("jar", ["cf", nextJar, "-C", classes, "."]);
    renameSync(nextJar, jarFile);
    if (inputHash) {
      mkdirSync(dirname(stampFile), { recursive: true });
      writeFileSync(stampFile, JSON.stringify({ inputHash, jarHash: sha256File(jarFile) }));
    }
  } finally {
    rmSync(nextJar, { force: true });
    rmSync(classes, { recursive: true, force: true });
  }
}

build();
