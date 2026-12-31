// The shipping app and the instrumented copies must use the same NSH runner profile.
export function runnerProfile(env = process.env) {
  return {
    // Building in one piece takes about 15 GB and most of an hour.
    CARGO_PROFILE_RUNNER_LTO: env.CARGO_PROFILE_RUNNER_LTO ?? "thin",
    CARGO_PROFILE_RUNNER_CODEGEN_UNITS: env.CARGO_PROFILE_RUNNER_CODEGEN_UNITS ?? "16",
    // As in rust/Cargo.toml, keep local paths out of the program.
    CARGO_PROFILE_RUNNER_TRIM_PATHS: env.CARGO_PROFILE_RUNNER_TRIM_PATHS ?? "object",
  };
}
