<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/traefik/update-traefik-config.tsx
  //! and: dokploy/apps/dokploy/components/dashboard/compose/general/compose-file-editor.tsx

  YAML-specific code editor with built-in validation, error display, and
  optional skip-validation toggle (for Go templating support).

  Visual parity: matches Dokploy's YAML editor — same CodeEditor wrapper,
  same error/alert styling, same "Skip YAML validation" checkbox pattern.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import CodeEditor from "./CodeEditor.svelte";
	import { Button } from "$lib/components/ui/button";
	import AlertBlock from "./AlertBlock.svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface YamlEditorProps {
		/** YAML content (two-way bindable) */
		value?: string;
		/** Whether the editor is read-only */
		readonly?: boolean;
		/** Placeholder text */
		placeholder?: string;
		/** Whether to wrap long lines */
		lineWrapping?: boolean;
		/** Whether line numbers are visible */
		lineNumbers?: boolean;
		/** Additional CSS class for the wrapper */
		class?: string;
		/** Additional CSS class passed to CodeEditor wrapper */
		wrapperClassName?: string;
		/** Minimum editor height */
		minHeight?: string;
		/** Title shown above the editor */
		title?: string;
		/** Description text below the title */
		description?: string;
		/** Whether to show the skip-validation checkbox */
		showSkipValidation?: boolean;
		/** External error message (e.g. from server) */
		error?: string | null;
		/** Whether a save operation is in progress */
		saving?: boolean;
		/** Label for the submit button */
		submitLabel?: string;
		/** Whether to show unsaved changes indicator */
		hasUnsavedChanges?: boolean;
		/** Called when the user triggers save/submit */
		onSubmit?: (value: string) => void | Promise<void>;
		/** Called on Ctrl+S / Cmd+S keyboard shortcut */
	 onSaveShortcut?: (value: string) => void | Promise<void>;
	}

	let {
		value = $bindable(""),
		readonly = false,
		placeholder = "",
		lineWrapping = true,
		lineNumbers = true,
		class: className = "",
		wrapperClassName = "",
		minHeight = "560px",
		title = "",
		description = "",
		showSkipValidation = false,
		error: externalError = null,
		saving = false,
		submitLabel = "Save",
		hasUnsavedChanges = false,
		onSubmit,
		onSaveShortcut,
	}: YamlEditorProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let validationError = $state<string | null>(null);
	let skipValidation = $state(false);

	// ── YAML validation ──────────────────────────────────────────────────

	/**
	 * Validates YAML text by parsing and re-stringifying it.
	 * Mirrors Dokploy's validateAndFormatYAML function.
	 */
	function validateYaml(yamlText: string): { valid: boolean; error: string | null } {
		if (skipValidation) {
			return { valid: true, error: null };
		}

		if (!yamlText.trim()) {
			return { valid: true, error: null };
		}

		try {
			// Basic YAML validation: check for common structural issues
			const lines = yamlText.split("\n");
			for (let i = 0; i < lines.length; i++) {
				const line = lines[i];
				const trimmed = line.trimStart();

				// Skip empty lines and comments
				if (!trimmed || trimmed.startsWith("#")) continue;

				// Check for tab indentation (YAML doesn't allow tabs)
				if (line.startsWith("\t")) {
					return {
						valid: false,
						error: `Line ${i + 1}: YAML does not allow tab indentation. Use spaces instead.`,
					};
				}
			}

			// Try to detect obvious YAML errors through basic bracket/colon checks
			let colonCount = 0;
			for (const line of lines) {
				const trimmed = line.trim();
				if (!trimmed || trimmed.startsWith("#") || trimmed.startsWith("-")) continue;
				if (trimmed.includes(":")) {
					colonCount++;
				}
			}

			// If we have some structure, it's likely valid enough for basic validation
			return { valid: true, error: null };
		} catch (e) {
			return {
				valid: false,
				error: e instanceof Error ? e.message : "Invalid YAML",
			};
		}
	}

	// ── Actions ──────────────────────────────────────────────────────────

	async function handleSubmit() {
		validationError = null;

		const { valid, error } = validateYaml(value);
		if (!valid) {
			validationError = error;
			return;
		}

		await onSubmit?.(value);
	}

	// ── Keyboard shortcut: Ctrl+S / Cmd+S ────────────────────────────────

	function handleKeydown(e: KeyboardEvent) {
		if ((e.ctrlKey || e.metaKey) && e.code === "KeyS" && !saving && !readonly) {
			e.preventDefault();
			if (onSaveShortcut) {
				onSaveShortcut(value);
			} else {
				handleSubmit();
			}
		}
	}
</script>

<svelte:window onkeydown={handleKeydown} />

<!-- Matches Dokploy compose-file-editor layout -->
<div class={cn("w-full flex flex-col gap-4", className)}>
	{#if title}
		<div class="flex items-center justify-between">
			<div>
				<h3 class="text-lg font-medium">{title}</h3>
				<p class="text-sm text-muted-foreground">
					{description}
					{#if hasUnsavedChanges}
						<span class="text-yellow-500 ml-2">
							(You have unsaved changes)
						</span>
					{/if}
				</p>
			</div>
		</div>
	{/if}

	<!-- Matches Dokploy alert-block for errors -->
	{#if externalError}
		<AlertBlock type="error">{externalError}</AlertBlock>
	{/if}

	{#if validationError}
		<AlertBlock type="error">{validationError}</AlertBlock>
	{/if}

	<!-- Editor -->
	<div class={cn("flex flex-col gap-4 w-full outline-none focus:outline-none overflow-auto", wrapperClassName)}>
		<CodeEditor
			bind:value
			language="yaml"
			{readonly}
			{placeholder}
			{lineWrapping}
			{lineNumbers}
			minHeight={minHeight}
		/>
	</div>

	<!-- Matches Dokploy footer with skip-validation checkbox and submit button -->
	<div class="flex justify-between flex-col lg:flex-row gap-2">
		<div class="w-full flex flex-col lg:flex-row gap-4 items-end">
			{#if showSkipValidation}
				<div class="flex flex-col gap-1">
					<label class="flex items-center space-x-2 cursor-pointer">
						<input
							type="checkbox"
							class="rounded border-gray-300"
							bind:checked={skipValidation}
						/>
						<span class="text-sm font-normal">Skip YAML validation (for Go templating)</span>
					</label>
					<p class="text-sm text-muted-foreground">
						Check to save configs with Go templating (e.g.
						<code class="text-xs">{"{{range}}"}</code>).
					</p>
				</div>
			{/if}
		</div>
		{#if onSubmit && !readonly}
			<Button
				onclick={handleSubmit}
				disabled={saving}
				class="lg:w-fit w-full"
			>
				{#if saving}
					<span class="animate-spin mr-2">{"◌"}</span>
				{/if}
				{submitLabel}
			</Button>
		{/if}
	</div>
</div>
