// The app over the sample list: what the pictures of every state open.
import "../../shell/start";
import "../../ui/fonts";
import "../../shell/provide";
import { mount } from "nsh";
import { Shell } from "../../shell/Shell";
import { provideAgentNews } from "./agent-news";
import { provideSidebarData } from "./data";
import { provideMachines } from "./machines";
import { sampleMachines, sampleNews, sampleSidebar } from "./sample";

provideSidebarData(sampleSidebar());
provideMachines(sampleMachines());
provideAgentNews(sampleNews);
mount(Shell);
