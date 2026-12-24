// The phone's screens in a window of a PC, for pictures and quick looks. On a phone App.tsx
// shows them by itself.
import "./src/shell/phone/pretend";
import "./src/shell/start";
import "./src/ui/fonts";
import "./src/shell/provide";
import { mount } from "nsh";
import { Phone } from "./src/shell/phone/Phone";

mount(Phone);
