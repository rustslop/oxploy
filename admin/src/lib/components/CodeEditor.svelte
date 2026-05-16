<script lang="ts">
	import { onMount } from "svelte";
	import * as monaco from "monaco-editor";
	import { cn } from "$lib/utils.js";

	// Configure web workers for Monaco's built-in languages
	import editorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
	import jsonWorker from "monaco-editor/esm/vs/language/json/json.worker?worker";

	self.MonacoEnvironment = {
		getWorker(_: string, label: string) {
			if (label === "json") {
				return new jsonWorker();
			}
			return new editorWorker();
		},
	};

	let {
		value = $bindable(""),
		language = "yaml" as "yaml" | "json" | "env",
		readonly = false,
		placeholder = "",
		class: className,
	}: {
		value?: string;
		language?: "yaml" | "json" | "env";
		readonly?: boolean;
		placeholder?: string;
		class?: string;
	} = $props();

	let container: HTMLDivElement | undefined = $state();
	let editor: monaco.editor.IStandaloneCodeEditor | undefined = $state();

	function getMonacoLanguage(lang: string): string {
		if (lang === "env") return "plaintext";
		return lang;
	}

	onMount(() => {
		if (!container) return;
		editor = monaco.editor.create(container, {
			value: value,
			language: getMonacoLanguage(language),
			theme: "vs-dark",
			readOnly: readonly,
			minimap: { enabled: false },
			wordWrap: "on",
			tabSize: 2,
			scrollBeyondLastLine: false,
			lineNumbers: "on",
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
		});
		editor.onDidChangeModelContent(() => {
			value = editor?.getValue() ?? "";
		});
		return () => editor?.dispose();
	});

	// Sync external value changes
	$effect(() => {
		if (editor && editor.getValue() !== value) {
			editor.setValue(value);
		}
	});

	// Sync language changes
	$effect(() => {
		if (editor) {
			const model = editor.getModel();
			if (model) {
				monaco.editor.setModelLanguage(model, getMonacoLanguage(language));
			}
		}
	});

	// Sync readonly changes
	$effect(() => {
		if (editor) {
			editor.updateOptions({ readOnly: readonly });
		}
	});
</script>

<div
	class={cn("h-full min-h-[300px] w-full rounded-md overflow-hidden", readonly && "opacity-80", className)}
	bind:this={container}
></div>
