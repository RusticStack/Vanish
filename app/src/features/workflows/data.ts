// Where the Workflows page has its data from: Rust, or invented data in tests and pictures.
import { cleanup, type Accessor } from "nsh";
import {
  Live, WorkflowList, Workflows, WorkflowStory,
  type WorkflowCard, type WorkflowEvidence, type WorkflowFacts, type WorkflowFileChange, type WorkflowFiles, type WorkflowFilter,
  type WorkflowLine, type WorkflowQuestion, type WorkflowRow, type WorkflowRunState,
} from "vanish-native";
import { client, liveList, liveValue, type LiveList } from "../../shell/api";
import { invented } from "./fixture";

export type * from "vanish-native";

/** The runs and open questions of a server. */
export interface RunList {
  rows: LiveList<WorkflowRow>;
  facts: Accessor<WorkflowFacts>;
  show(filter: WorkflowFilter): void;
  /** An open question, or one answered here. */
  question(key: string): WorkflowQuestion | null;
  answered(key: string, choice: string): void;
  forgetAnswers(): void;
}

export interface RunStory {
  state: Accessor<WorkflowRunState>;
  lines: LiveList<WorkflowLine>;
  card(key: string): WorkflowCard | null;
  evidence(): readonly WorkflowEvidence[];
}

export interface WorkflowsData {
  connected(server: string): boolean;
  list(server: string): RunList;
  story(server: string, run: string): RunStory;
  answer(server: string, question: WorkflowQuestion, choice: string, reason: string): Promise<void>;
  resume(server: string, run: string): Promise<void>;
  cancel(server: string, run: string): Promise<void>;
  files(server: string): Promise<WorkflowFiles>;
  saveFile(server: string, name: string, source: string, ifSource: string | null): Promise<WorkflowFileChange>;
  deleteFile(server: string, name: string): Promise<WorkflowFileChange>;
}

const live: WorkflowsData = {
  connected: (server) => client().connections().some((connection) => connection.server === server && connection.connected),
  list(server) {
    const source = new WorkflowList(server);
    cleanup(() => source.dispose());
    return {
      rows: liveList(source),
      facts: liveValue({ now: () => source.facts(), onChange: (listener: (facts: WorkflowFacts) => void) => source.onFacts(listener) }),
      show: (filter) => source.show(filter),
      question: (key) => source.question(key),
      answered: (key, choice) => source.answered(key, choice),
      forgetAnswers: () => source.forgetAnswers(),
    };
  },
  story(server, run) {
    const source = new WorkflowStory(server, run);
    cleanup(() => source.dispose());
    return {
      state: liveValue({ now: () => source.now(), onChange: (listener: (state: WorkflowRunState) => void) => source.onState(listener) }),
      lines: liveList(source),
      card: (key) => source.card(key),
      evidence: () => source.evidence(),
    };
  },
  answer: (server, question, choice, reason) => Workflows.answer(server, question.runId, question.name, choice, reason || null),
  resume: (server, run) => Workflows.resume(server, run),
  cancel: (server, run) => Workflows.cancel(server, run),
  files: (server) => Workflows.files(server),
  saveFile: (server, name, source, ifSource) => Workflows.saveFile(server, name, source, ifSource),
  deleteFile: (server, name) => Workflows.deleteFile(server, name),
};

export const workflows: WorkflowsData = Live.fixtures() ? invented() : live;
