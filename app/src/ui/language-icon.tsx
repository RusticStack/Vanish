import { Image, type ImageAsset } from "nsh";
import astro from "./languages/astro.svg";
import bash from "./languages/bash.svg";
import c from "./languages/c.svg";
import cpp from "./languages/cpp.svg";
import css from "./languages/css.svg";
import database from "./languages/database.svg";
import docker from "./languages/docker.svg";
import git from "./languages/git.svg";
import go from "./languages/go.svg";
import graphql from "./languages/graphql.svg";
import html from "./languages/html.svg";
import javascript from "./languages/javascript.svg";
import json from "./languages/json.svg";
import markdown from "./languages/markdown.svg";
import python from "./languages/python.svg";
import react from "./languages/react.svg";
import ruby from "./languages/ruby.svg";
import rust from "./languages/rust.svg";
import sass from "./languages/sass.svg";
import svelte from "./languages/svelte.svg";
import svg from "./languages/svg.svg";
import swift from "./languages/swift.svg";
import table from "./languages/table.svg";
import terraform from "./languages/terraform.svg";
import typescript from "./languages/typescript.svg";
import vue from "./languages/vue.svg";
import wasm from "./languages/wasm.svg";
import yml from "./languages/yml.svg";
import zig from "./languages/zig.svg";
import { cx } from "./cx";

// Each with the names people write after a code fence, and the endings of its files.
const marks: [ImageAsset, string][] = [
  [astro, "astro"],
  [bash, "bash sh zsh fish shell shellscript console powershell pwsh ps1 bat cmd"],
  [c, "c h"],
  [cpp, "cpp c++ cc cxx hpp"],
  [css, "css"],
  [database, "sql sqlite postgres postgresql mysql plsql"],
  [docker, "docker dockerfile"],
  [git, "diff patch gitignore gitattributes"],
  [go, "go golang"],
  [graphql, "graphql gql"],
  [html, "html htm"],
  [javascript, "javascript js mjs cjs"],
  [json, "json jsonc json5 jsonl"],
  [markdown, "markdown md mdx"],
  [python, "python py"],
  [react, "tsx jsx"],
  [ruby, "ruby rb"],
  [rust, "rust rs"],
  [sass, "sass scss"],
  [svelte, "svelte"],
  [svg, "svg"],
  [swift, "swift"],
  [table, "csv tsv"],
  [terraform, "terraform tf hcl"],
  [typescript, "typescript ts mts cts"],
  [vue, "vue"],
  [wasm, "wasm wat"],
  [yml, "yaml yml"],
  [zig, "zig"],
];
const byName = new Map(marks.flatMap(([mark, names]) => names.split(" ").map((name) => [name, mark] as const)));

/** The mark of a language, by its name or by the name of a file in it. */
export const languageMark = (name: string): ImageAsset | undefined => byName.get(name.slice(name.lastIndexOf(".") + 1).toLowerCase());

/** A language's own mark, in its colors. */
export function LanguageIcon(props: { mark: ImageAsset; name?: string; class?: string }) {
  return <Image src={props.mark} class={cx("size-3.5 shrink-0", props.class)} accessibilityLabel={props.name} accessibilityElementsHidden={props.name === undefined} />;
}
