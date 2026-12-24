// The phone over the sample chats, with a computer that is there: what the pictures of a chat open.
import "./pretend";
import "../start";
import "./sample-computer";
import "../../ui/fonts";
import "../provide";
import { host, mount } from "nsh";
import { receive } from "../../features/phone/shared";
import { Phone } from "./Phone";

// What another app shares comes from Android; a test sends it here.
host.on("shared", (data) => receive(data as Parameters<typeof receive>[0]));
mount(Phone);
