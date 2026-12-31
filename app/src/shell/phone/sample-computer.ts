// Before the phone's modules load: they read the computers once as they do.
import { Computers } from "vanish-native";

if (Computers.now().computers.length === 0) Computers.add("studio-pc", "8264", "Studio PC", null);
