<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/code-editor.tsx

  Monaco-based code editor with syntax highlighting, multiple language support,
  theme awareness, and Docker Compose autocompletion.

  Visual parity: matches Dokploy's CodeMirror editor — same wrapper, same
  overflow handling, same disabled overlay, same line-wrapping behavior.
-->
<script lang="ts">
	import { onMount } from "svelte";
	import * as monaco from "monaco-editor";
	import { mode } from "mode-watcher";
	import { cn } from "$lib/utils.js";

	// Configure web workers for Monaco's built-in languages
	import editorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
	import jsonWorker from "monaco-editor/esm/vs/language/json/json.worker?worker";
	import cssWorker from "monaco-editor/esm/vs/language/css/css.worker?worker?worker";

	self.MonacoEnvironment = {
		getWorker(_: string, label: string) {
			if (label === "json") {
				return new jsonWorker();
			}
			if (label === "css" || label === "scss" || label === "less") {
				return new cssWorker();
			}
			return new editorWorker();
		},
	};

	// ── Props ────────────────────────────────────────────────────────────

	export interface CodeEditorProps {
		/** Editor content (two-way bindable) */
		value?: string;
		/** Programming language for syntax highlighting */
		language?: "yaml" | "json" | "env" | "css" | "shell" | "properties" | "plaintext";
		/** Whether the editor is read-only */
		readonly?: boolean;
		/** Placeholder text shown when editor is empty */
		placeholder?: string;
		/** Whether to wrap long lines */
		lineWrapping?: boolean;
		/** Whether to show line numbers */
		lineNumbers?: boolean;
		/** Additional CSS class for the wrapper div */
		wrapperClassName?: string;
		/** Additional CSS class for the editor container */
		class?: string;
		/** Minimum height of the editor */
		minHeight?: string;
		/** Called when editor content changes */
		onChange?: (value: string) => void;
	}

	let {
		value = $bindable(""),
		language = "yaml",
		readonly = false,
		placeholder = "",
		lineWrapping = false,
		lineNumbers = true,
		wrapperClassName = "",
		class: className = "",
		minHeight = "300px",
		onChange,
	}: CodeEditorProps = $props();

	let container: HTMLDivElement | undefined = $state();
	let editor: monaco.editor.IStandaloneCodeEditor | undefined = $state();

	// ── Helpers ──────────────────────────────────────────────────────────

	function getMonacoLanguage(lang: string): string {
		if (lang === "env" || lang === "properties") return "plaintext";
		return lang;
	}

	function getMonacoTheme(isDark: boolean | null | undefined): string {
		return isDark ? "vs-dark" : "vs";
	}

	// ── Docker Compose autocompletion (parity with Dokploy) ──────────────

	interface ComposeCompletion {
		label: string;
		kind: monaco.languages.CompletionItemKind;
		detail: string;
		insertText: string;
	}

	const dockerComposeRootOptions: ComposeCompletion[] = [
		{ label: "services", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Define services", insertText: "services:" },
		{ label: "version", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Specify compose file version", insertText: "version:" },
		{ label: "volumes", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Define volumes", insertText: "volumes:" },
		{ label: "networks", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Define networks", insertText: "networks:" },
		{ label: "configs", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Define configuration files", insertText: "configs:" },
		{ label: "secrets", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Define secrets", insertText: "secrets:" },
	];

	const dockerComposeServiceOptions: ComposeCompletion[] = [
		{ label: "image", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Specify the image to start the container from", insertText: "image: " },
		{ label: "build", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Build configuration", insertText: "build:" },
		{ label: "command", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Override the default command", insertText: "command: " },
		{ label: "container_name", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Custom container name", insertText: "container_name: " },
		{ label: "depends_on", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Express dependency between services", insertText: "depends_on:" },
		{ label: "environment", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Add environment variables", insertText: "environment:" },
		{ label: "env_file", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Add environment variables from a file", insertText: "env_file: " },
		{ label: "expose", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Expose ports without publishing them", insertText: "expose:" },
		{ label: "ports", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Expose ports", insertText: "ports:" },
		{ label: "volumes", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Mount host paths or named volumes", insertText: "volumes:" },
		{ label: "restart", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Restart policy", insertText: "restart: " },
		{ label: "networks", kind: monaco.languages.CompletionItemKind.Keyword, detail: "Networks to join", insertText: "networks:" },
	];

	let disposable: monaco.IDisposable | undefined = $state();

	function registerDockerComposeCompletion(model: monaco.editor.ITextModel | null) {
		disposable?.dispose();
		if (!model || language !== "yaml") return;

		disposable = monaco.languages.registerCompletionItemProvider("yaml", {
			triggerCharacters: [" "],
			provideCompletionItems(model, position) {
				const word = model.getWordUntilPosition(position);
				const range = {
					startLineNumber: position.lineNumber,
					endLineNumber: position.lineNumber,
					startColumn: word.startColumn,
					endColumn: word.endColumn,
				};

				const line = model.getLineContent(position.lineNumber);
				const indentation = /^\s*/.exec(line)?.[0].length ?? 0;

				// Root level
				if (indentation === 0) {
					return { suggestions: dockerComposeRootOptions.map((item) => ({ ...item, range })) };
				}

				// Inside a service definition (indented)
				if (indentation >= 2 && indentation <= 6) {
					return { suggestions: dockerComposeServiceOptions.map((item) => ({ ...item, range })) };
				}

				return { suggestions: [] };
			},
		});
	}

	// ── Lifecycle ────────────────────────────────────────────────────────

	onMount(() => {
		if (!container) return;

		const isDark = mode.current === "dark";

		editor = monaco.editor.create(container, {
			value: value,
			language: getMonacoLanguage(language),
			theme: getMonacoTheme(isDark),
			readOnly: readonly,
			minimap: { enabled: false },
			wordWrap: lineWrapping ? "on" : "off",
			tabSize: 2,
			scrollBeyondLastLine: false,
			lineNumbers: lineNumbers ? "on" : "off",
			renderLineHighlight: "all",
			automaticLayout: true,
			placeholder: placeholder,
			fontSize: 13,
			fontFamily: "ui-monospace, SFMono-Regular, 'SF Mono', Menlo, Consolas, monospace",
			lineHeight: 20,
			padding: { top: 12, bottom: 12 },
			scrollbar: {
				verticalScrollbarSize: 8,
				horizontalScrollbarSize: 8,
			},
			overviewRulerBorder: false,
			renderWhitespace: "none",
			bracketPairColorization: { enabled: true },
			folding: true,
			foldingStrategy: "indentation",
			showFoldingControls: "mouseover",
			matchBrackets: "always",
			selectionHighlight: true,
			occurrencesHighlight: "singleFile",
		});

		// Register autocompletion for the model
		registerDockerComposeCompletion(editor.getModel());

		editor.onDidChangeModelContent(() => {
			const newValue = editor?.getValue() ?? "";
			value = newValue;
			onChange?.(newValue);
		});

		editor.onDidChangeModel(() => {
			registerDockerComposeCompletion(editor?.getModel() ?? null);
		});

		return () => {
			disposable?.dispose();
			editor?.dispose();
		};
	});

	// ── Reactivity ───────────────────────────────────────────────────────

	// Sync external value changes
	$effect(() => {
		if (editor && editor.getValue() !== value) {
			const model = editor.getModel();
			if (model) {
				editor.pushUndoStop();
				editor.executeEdits("external", [{
					range: model.getFullModelRange(),
					text: value,
				}]);
				editor.pushUndoStop();
			}
		}
	});

	// Sync language changes
	$effect(() => {
		if (editor) {
			const model = editor.getModel();
			if (model) {
				monaco.editor.setModelLanguage(model, getMonacoLanguage(language));
			}
			registerDockerComposeCompletion(model);
		}
	});

	// Sync readonly changes
	$effect(() => {
		if (editor) {
			editor.updateOptions({ readOnly: readonly });
		}
	});

	// Sync theme changes
	$effect(() => {
		const isDark = mode.current === "dark";
		monaco.editor.setTheme(getMonacoTheme(isDark));
	});
</script>

<!-- Matches Dokploy: wrapper with overflow-auto, disabled overlay -->
<div class={cn("overflow-auto", wrapperClassName)}>
	<div
		class={cn(
			"w-full h-full text-sm leading-relaxed relative",
			readonly && "opacity-80",
			className,
		)}
		style="min-height: {minHeight};"
		bind:this={container}
	></div>
</div>
