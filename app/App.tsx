import "./src/shell/start";
import "./src/ui/fonts";
import "./src/shell/provide";
import { mount } from "nsh";
import { Phone } from "./src/shell/phone/Phone";
import { Shell } from "./src/shell/Shell";
import { onPhone } from "./src/ui";

mount(onPhone() ? Phone : Shell);
