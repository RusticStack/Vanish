// The app over the sample list: what the pictures of every state open.
import "../../shell/start";
import "../../ui/fonts";
import "../../shell/provide";
import { mount } from "nsh";
import { Shell } from "../../shell/Shell";
import { provideSidebarData } from "./data";
import { provideMachines } from "./machines";
import { sampleMachines, sampleSidebar } from "./sample";

provideSidebarData(sampleSidebar());
provideMachines(sampleMachines());
mount(Shell);
