<script lang="ts">
  import { onMount } from "svelte";
  import { EditorState, Compartment, type Extension } from "@codemirror/state";
  import {
    EditorView,
    keymap,
    lineNumbers,
    highlightActiveLine,
    highlightActiveLineGutter,
    drawSelection,
    highlightSpecialChars,
  } from "@codemirror/view";
  import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
  import { searchKeymap, highlightSelectionMatches } from "@codemirror/search";
  import { bracketMatching, indentOnInput, syntaxHighlighting, HighlightStyle, StreamLanguage, foldGutter } from "@codemirror/language";
  import { tags as t } from "@lezer/highlight";
  import { json } from "@codemirror/lang-json";
  import { yaml } from "@codemirror/lang-yaml";
  import { properties } from "@codemirror/legacy-modes/mode/properties";
  import { toml } from "@codemirror/legacy-modes/mode/toml";

  let {
    value,
    language,
    onchange,
    onsave,
  }: { value: string; language: string; onchange?: (v: string) => void; onsave?: () => void } = $props();

  let host: HTMLDivElement;
  let view: EditorView | undefined;
  const lang = new Compartment();

  const highlight = HighlightStyle.define([
    { tag: [t.keyword, t.bool, t.null], color: "var(--accent)" },
    { tag: [t.propertyName, t.definition(t.propertyName), t.attributeName], color: "var(--text)" },
    { tag: [t.string, t.special(t.string)], color: "var(--ok)" },
    { tag: [t.number, t.integer, t.float], color: "var(--warn)" },
    { tag: [t.comment, t.lineComment, t.blockComment], color: "var(--text-3)", fontStyle: "italic" },
    { tag: [t.punctuation, t.separator, t.bracket, t.operator], color: "var(--text-2)" },
    { tag: [t.heading, t.className, t.typeName], color: "var(--accent)", fontWeight: "600" },
    { tag: t.invalid, color: "var(--err)" },
  ]);

  const theme = EditorView.theme({
    "&": { backgroundColor: "var(--bg)", color: "var(--text)" },
    ".cm-content": { caretColor: "var(--text)", padding: "8px 0" },
    ".cm-cursor": { borderLeftColor: "var(--text)" },
    ".cm-gutters": { backgroundColor: "var(--bg)", color: "var(--text-3)", border: "none", paddingLeft: "6px" },
    ".cm-activeLineGutter": { backgroundColor: "transparent", color: "var(--text-2)" },
    ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--text) 3.5%, transparent)" },
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": {
      backgroundColor: "color-mix(in srgb, var(--accent) 28%, transparent) !important",
    },
    ".cm-selectionMatch": { backgroundColor: "color-mix(in srgb, var(--accent) 14%, transparent)" },
    ".cm-matchingBracket": { backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent)", outline: "none" },
    ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--warn) 30%, transparent)" },
    ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: "color-mix(in srgb, var(--warn) 55%, transparent)" },
    ".cm-panels": { backgroundColor: "var(--surface)", color: "var(--text)", borderColor: "var(--border)" },
    ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--border)" },
    ".cm-panel.cm-search": { padding: "6px 8px", fontFamily: "var(--font-sans)", fontSize: "12px" },
    ".cm-panel.cm-search input, .cm-panel.cm-search button": {
      fontFamily: "inherit",
      fontSize: "12px",
      borderRadius: "3px",
    },
    ".cm-textfield": { backgroundColor: "var(--surface-2)", border: "1px solid var(--border)", color: "var(--text)" },
    ".cm-button": { backgroundImage: "none", backgroundColor: "var(--surface-2)", border: "1px solid var(--border)", color: "var(--text)" },
    ".cm-foldGutter span": { color: "var(--text-3)" },
  });

  function languageFor(name: string): Extension {
    switch (name) {
      case "json":
        return json();
      case "yaml":
        return yaml();
      case "properties":
        return StreamLanguage.define(properties);
      case "toml":
        return StreamLanguage.define(toml);
      default:
        return [];
    }
  }

  onMount(() => {
    view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: value,
        extensions: [
          lineNumbers(),
          foldGutter(),
          highlightActiveLineGutter(),
          highlightSpecialChars(),
          history(),
          drawSelection(),
          indentOnInput(),
          bracketMatching(),
          highlightActiveLine(),
          highlightSelectionMatches(),
          syntaxHighlighting(highlight),
          EditorState.tabSize.of(2),
          keymap.of([
            { key: "Mod-s", preventDefault: true, run: () => (onsave?.(), true) },
            indentWithTab,
            ...defaultKeymap,
            ...historyKeymap,
            ...searchKeymap,
          ]),
          lang.of(languageFor(language)),
          theme,
          EditorView.updateListener.of((u) => {
            if (u.docChanged) onchange?.(u.state.doc.toString());
          }),
        ],
      }),
    });
    view.focus();
    return () => view?.destroy();
  });

  // Replace the document when a different file is loaded.
  $effect(() => {
    const v = value;
    if (view && view.state.doc.toString() !== v) {
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: v } });
    }
  });

  $effect(() => {
    const l = language;
    view?.dispatch({ effects: lang.reconfigure(languageFor(l)) });
  });
</script>

<div bind:this={host} class="h-full min-h-0 overflow-hidden"></div>
