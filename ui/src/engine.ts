// The commands of crates/frames-app. Every place in a text is as CodeMirror counts it.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface Entry {
  title: string;
  kind: "page" | "heading" | "external" | "file" | "missing";
  file: string | null;
  /** The page's name on the website. A file can have more than one page. */
  page: string | null;
  children: Entry[];
}

export interface Problem {
  file: string;
  /** The file, seen from the project's folder. */
  shown: string;
  /** The line and the column, from 1. The column counts characters. */
  place: [number, number] | null;
  severity: "error" | "warning" | "not-yet";
  message: string;
}

export interface Project {
  title: string;
  format: string;
  folder: string;
  root: string | null;
  tree: Entry[];
  pages: { file: string; output: string }[];
  problems: Problem[];
  /** The versions of the open files that this is about. */
  versions: Record<string, number>;
}

export interface Offer {
  kind: "element" | "attribute" | "value" | "end tag";
  label: string;
  text: string;
  /** Where the cursor goes in the text. */
  cursor: number;
  about: string | null;
  required: boolean;
}

export interface Change {
  from: number;
  to: number;
  text: string;
}

export const firstProject = () => invoke<Project | null>("first_project");
export const chooseProject = () => invoke<Project | null>("choose_project");
export const openFile = (file: string) => invoke<{ text: string; version: number; changed: boolean }>("open_file", { file });
export const change = (file: string, version: number, changes: Change[], length: number) =>
  invoke<number>("change", { file, version, changes, length });
export const complete = (file: string, place: number) =>
  invoke<{ from: number; onlyIfAsked: boolean; offers: Offer[] } | null>("complete", { file, place });
export const check = () => invoke<Project>("check");
/** The page with this name, or else the file's first. */
export const preview = (file: string, page: string | null) => invoke<{ html: string; output: string } | null>("preview", { file, page });
/** A link in the preview was followed, on systems where the page itself can't see that. */
export const onLink = (then: (address: string) => void) => listen<string>("link", (event) => then(event.payload));
export const save = (file: string) => invoke<void>("save", { file });
