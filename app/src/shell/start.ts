// Imported before every other module: Rust reads the threads of the last run while the
// screens load.
import { Live } from "vanish-native";

if (!Live.fixtures()) Live.start();
// With invented data too: it also does what calls into Rust leave to be done.
void Live.run();
