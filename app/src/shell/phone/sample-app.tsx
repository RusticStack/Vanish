// The phone over the sample list, with a computer that is there: what the pictures open.
import "./pretend";
import "../start";
import "./sample-computer";
import "../../ui/fonts";
import "../provide";
import { mount } from "nsh";
import { provideSidebarData } from "../../features/sidebar/data";
import { sampleSidebar } from "../../features/sidebar/sample";
import { Phone } from "./Phone";

provideSidebarData(sampleSidebar());
mount(Phone);
