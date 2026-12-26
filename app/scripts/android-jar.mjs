// Compiles app/android/java into the jar that nsh.json packages; package-android.mjs does it by itself.
// Needs ANDROID_HOME and a JDK of 17 or newer on JAVA_HOME.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const android = join(dirname(fileURLToPath(import.meta.url)), "../android");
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

const platforms = join(process.env.ANDROID_HOME, "platforms");
const newest = readdirSync(platforms).sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
const sources = readdirSync(join(android, "java"), { recursive: true }).filter((file) => file.endsWith(".java")).map((file) => join(android, "java", file));
const classes = mkdtempSync(join(tmpdir(), "vanish-jar-"));
try {
  jdk("javac", [...javacOptions(), "--release", "11", "-Xlint:all", "-Werror", "-classpath", join(platforms, newest, "android.jar"), "-d", classes, ...sources]);
  jdk("jar", ["cf", join(android, "vanish-keepalive.jar"), "-C", classes, "."]);
} finally {
  rmSync(classes, { recursive: true, force: true });
}
