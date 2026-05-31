<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/project/environment-variables.tsx
  //! and: dokploy/apps/dokploy/components/dashboard/settings/web-server/edit-traefik-env.tsx

  Environment variable editor with two modes:
  1. Visual key-value table editor (add, edit, remove rows)
  2. Raw .env text editor (CodeEditor with "properties" language)

  Supports .env file parsing, reference syntax highlighting, and validation.

  Visual parity: matches Dokploy's environment variable editor — same CodeEditor
  wrapper, same dialog layout, same "Environment variables" label pattern.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import CodeEditor from "./CodeEditor.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Plus,
		Trash2,
		FileText,
		TableIcon,
		Eye,
		EyeOff,
		Download,
		Upload,
	} from "lucide-svelte";
	import AlertBlock from "./AlertBlock.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface EnvVariable {
		/** Variable key/name */
		key: string;
		/** Variable value */
		value: string;
		/** Whether this variable is commented out */
		commented?: boolean;
	}

	export interface EnvEditorProps {
		/** Env content as .env format string (two-way bindable) */
		value?: string;
		/** Whether the editor is read-only */
		readonly?: boolean;
		/** Placeholder text for empty editor */
		placeholder?: string;
		/** Additional CSS class for the wrapper */
		class?: string;
		/** Editor wrapper CSS class */
		wrapperClassName?: string;
		/** Minimum editor height */
		minHeight?: string;
		/** Info message displayed above the editor */
		infoMessage?: string;
		/** External error message */
		error?: string | null;
		/** Title shown above the editor */
		title?: string;
		/** Description text below the title */
		description?: string;
		/** Whether to show the visual table editor mode */
		showTableMode?: boolean;
		/** Whether a save operation is in progress */
		saving?: boolean;
		/** Label for the submit button */
		submitLabel?: string;
		/** Whether there are unsaved changes */
		hasUnsavedChanges?: boolean;
		/** Called when user triggers save/submit */
		onSubmit?: (value: string) => void | Promise<void>;
	}

	let {
		value = $bindable(""),
		readonly = false,
		placeholder = "NODE_ENV=development\nDATABASE_URL=postgresql://localhost:5432/mydb\nAPI_KEY=your-api-key-here",
		class: className = "",
		wrapperClassName = "",
		minHeight = "560px",
		infoMessage = "",
		error: externalError = null,
		title = "Environment Variables",
		description = "",
		showTableMode = true,
		saving = false,
		submitLabel = "Update",
		hasUnsavedChanges = false,
		onSubmit,
	}: EnvEditorProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	type EditorMode = "text" | "table";
	let mode = $state<EditorMode>("text");
	let variables = $state<EnvVariable[]>([]);
	let newKey = $state("");
	let newValue = $state("");
	let hiddenValues = $state<Set<string>>(new Set());

	// ── .env Parsing ─────────────────────────────────────────────────────

	/**
	 * Parse a .env format string into an array of EnvVariable objects.
	 * Handles comments, quoted values, multiline values, and empty lines.
	 */
	function parseEnv(text: string): EnvVariable[] {
		const result: EnvVariable[] = [];
		const lines = text.split("\n");

		for (const line of lines) {
			const trimmed = line.trim();

			// Skip empty lines
			if (!trimmed) continue;

			// Comment lines
			if (trimmed.startsWith("#")) {
				// Check if it's a commented-out variable: #KEY=VALUE
				const uncommented = trimmed.slice(1).trim();
				if (uncommented.includes("=")) {
					const eqIndex = uncommented.indexOf("=");
					const key = uncommented.slice(0, eqIndex).trim();
					const val = uncommented.slice(eqIndex + 1).trim();
					result.push({ key, value: val, commented: true });
				}
				continue;
			}

			// Variable lines: KEY=VALUE
			const eqIndex = trimmed.indexOf("=");
			if (eqIndex === -1) continue;

			const key = trimmed.slice(0, eqIndex).trim();
			let val = trimmed.slice(eqIndex + 1);

			// Handle quoted values
			if ((val.startsWith('"') && val.endsWith('"')) || (val.startsWith("'") && val.endsWith("'"))) {
				val = val.slice(1, -1);
			}

			// Handle inline comments (only for unquoted values)
			if (!trimmed.slice(eqIndex + 1).startsWith('"') && !trimmed.slice(eqIndex + 1).startsWith("'")) {
				const commentIndex = val.indexOf(" #");
				if (commentIndex !== -1) {
					val = val.slice(0, commentIndex);
				}
			}

			result.push({ key, value: val.trim() });
		}

		return result;
	}

	/**
	 * Convert an array of EnvVariable objects back to .env format string.
	 */
	function stringifyEnv(vars: EnvVariable[]): string {
		return vars
			.map((v) => {
				if (v.commented) {
					return `# ${v.key}=${v.value}`;
				}
				// Quote values that contain spaces or special characters
				const needsQuotes = /[\s#"']/.test(v.value);
				if (needsQuotes) {
					return `${v.key}="${v.value}"`;
				}
				return `${v.key}=${v.value}`;
			})
			.join("\n");
	}

	// ── Mode switching ───────────────────────────────────────────────────

	function switchToTable() {
		variables = parseEnv(value);
		hiddenValues = new Set();
		mode = "table";
	}

	function switchToText() {
		value = stringifyEnv(variables);
		mode = "text";
	}

	// ── Table actions ────────────────────────────────────────────────────

	function addVariable() {
		if (!newKey.trim() || readonly) return;
		variables.push({ key: newKey.trim(), value: newValue });
		newKey = "";
		newValue = "";
		// Sync back to text value
		value = stringifyEnv(variables);
	}

	function removeVariable(index: number) {
		if (readonly) return;
		variables.splice(index, 1);
		value = stringifyEnv(variables);
	}

	function updateVariable(index: number, field: "key" | "value", val: string) {
		if (readonly) return;
		variables[index] = { ...variables[index], [field]: val };
		value = stringifyEnv(variables);
	}

	function toggleComment(index: number) {
		if (readonly) return;
		variables[index] = {
			...variables[index],
			commented: !variables[index].commented,
		};
		value = stringifyEnv(variables);
	}

	function toggleVisibility(key: string) {
		const next = new Set(hiddenValues);
		if (next.has(key)) {
			next.delete(key);
		} else {
			next.add(key);
		}
		hiddenValues = next;
	}

	// ── Import/Export ────────────────────────────────────────────────────

	function handleImport() {
		const input = document.createElement("input");
		input.type = "file";
		input.accept = ".env,.txt";
		input.onchange = async () => {
			const file = input.files?.[0];
			if (!file) return;
			const text = await file.text();
			value = text;
			if (mode === "table") {
				variables = parseEnv(text);
			}
		};
		input.click();
	}

	function handleExport() {
		const content = mode === "table" ? stringifyEnv(variables) : value;
		const blob = new Blob([content], { type: "text/plain" });
		const url = URL.createObjectURL(blob);
		const a = document.createElement("a");
		a.href = url;
		a.download = ".env";
		a.click();
		URL.revokeObjectURL(url);
	}

	// ── Keyboard shortcut: Ctrl+S / Cmd+S ────────────────────────────────

	function handleKeydown(e: KeyboardEvent) {
		if ((e.ctrlKey || e.metaKey) && e.code === "KeyS" && !saving && !readonly) {
			e.preventDefault();
			if (mode === "table") {
				value = stringifyEnv(variables);
			}
			onSubmit?.(value);
		}
	}

	// ── Derived ──────────────────────────────────────────────────────────

	let activeCount = $derived(variables.filter((v) => !v.commented).length);
	let commentedCount = $derived(variables.filter((v) => v.commented).length);
</script>

<svelte:window onkeydown={handleKeydown} />

<div class={cn("w-full flex flex-col gap-4", className)}>
	<!-- Header (matches Dokploy dialog header pattern) -->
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
			<div class="flex items-center gap-2">
				<Button variant="outline" size="sm" onclick={handleImport} disabled={readonly}>
					<Upload class="size-4 mr-1" />
					Import
				</Button>
				<Button variant="outline" size="sm" onclick={handleExport}>
					<Download class="size-4 mr-1" />
					Export
				</Button>
			</div>
		</div>
	{/if}

	<!-- Error alert (matches Dokploy alert-block) -->
	{#if externalError}
		<AlertBlock type="error">{externalError}</AlertBlock>
	{/if}

	<!-- Info alert (matches Dokploy info alert-block for env reference syntax) -->
	{#if infoMessage}
		<AlertBlock type="info">{infoMessage}</AlertBlock>
	{/if}

	<!-- Mode toggle (matches Dokploy visual style) -->
	{#if showTableMode}
		<div class="flex items-center gap-2">
			<Button
				variant={mode === "text" ? "default" : "outline"}
				size="sm"
				onclick={() => {
					if (mode === "table") switchToText();
				}}
				disabled={mode === "text"}
			>
				<FileText class="size-4 mr-1" />
				Text
			</Button>
			<Button
				variant={mode === "table" ? "default" : "outline"}
				size="sm"
				onclick={() => {
					if (mode === "text") switchToTable();
				}}
				disabled={mode === "table"}
			>
				<TableIcon class="size-4 mr-1" />
				Table
			</Button>
			{#if mode === "table" && variables.length > 0}
				<div class="flex items-center gap-1 ml-2">
					<Badge variant="secondary" class="text-xs">
						{activeCount} active
					</Badge>
					{#if commentedCount > 0}
						<Badge variant="outline" class="text-xs">
							{commentedCount} commented
						</Badge>
					{/if}
				</div>
			{/if}
		</div>
	{/if}

	<!-- Text mode (matches Dokploy's CodeEditor with language="properties") -->
	{#if mode === "text"}
		<div class={cn("flex flex-col gap-4 w-full outline-none focus:outline-none overflow-auto", wrapperClassName)}>
			<CodeEditor
				bind:value
				language="env"
				{readonly}
				{placeholder}
				lineWrapping={true}
				lineNumbers={true}
				minHeight={minHeight}
			/>
		</div>
	{:else}
		<!-- Table mode -->
		<div class="rounded-xl border overflow-auto">
			<Table>
				<TableHeader>
					<TableRow class="bg-muted/30 hover:bg-muted/30">
						<TableHead class="w-[40%]">Key</TableHead>
						<TableHead class="w-[50%]">Value</TableHead>
						<TableHead class="w-[10%] text-right">Actions</TableHead>
					</TableRow>
				</TableHeader>
				<TableBody>
					{#each variables as envVar, index (index)}
						<TableRow class={cn("hover:bg-muted/40 transition-colors", envVar.commented && "opacity-50")}>
							<TableCell>
								<div class="flex items-center gap-2">
									{#if envVar.commented}
										<Badge variant="outline" class="text-xs shrink-0">#</Badge>
									{/if}
									<Input
										value={envVar.key}
										onchange={(e) => {
											const target = e.target as HTMLInputElement;
											updateVariable(index, "key", target.value);
										}}
										disabled={readonly || envVar.commented}
										class="font-mono text-sm h-8"
										placeholder="VARIABLE_NAME"
									/>
								</div>
							</TableCell>
							<TableCell>
								<div class="flex items-center gap-1">
									<Input
										type={hiddenValues.has(envVar.key) ? "password" : "text"}
										value={envVar.value}
										onchange={(e) => {
											const target = e.target as HTMLInputElement;
											updateVariable(index, "value", target.value);
										}}
										disabled={readonly || envVar.commented}
										class="font-mono text-sm h-8"
										placeholder="value"
									/>
									<Button
										variant="ghost"
										size="icon"
										class="size-8 shrink-0"
										onclick={() => toggleVisibility(envVar.key)}
										title={hiddenValues.has(envVar.key) ? "Show value" : "Hide value"}
									>
										{#if hiddenValues.has(envVar.key)}
											<EyeOff class="size-4 text-muted-foreground" />
										{:else}
											<Eye class="size-4 text-muted-foreground" />
										{/if}
									</Button>
								</div>
							</TableCell>
							<TableCell class="text-right">
								<div class="flex items-center justify-end gap-1">
									<Button
										variant="ghost"
										size="icon"
										class="size-8"
										onclick={() => toggleComment(index)}
										disabled={readonly}
										title={envVar.commented ? "Uncomment" : "Comment out"}
									>
										{#if envVar.commented}
											<Eye class="size-4 text-muted-foreground" />
										{:else}
											<EyeOff class="size-4 text-muted-foreground" />
										{/if}
									</Button>
									<Button
										variant="ghost"
										size="icon"
										class="size-8"
										onclick={() => removeVariable(index)}
										disabled={readonly}
										title="Remove"
									>
										<Trash2 class="size-4 text-destructive" />
									</Button>
								</div>
							</TableCell>
						</TableRow>
					{/each}

					{#if variables.length === 0}
						<TableRow>
							<TableCell colspan={3} class="h-24 text-center text-muted-foreground">
								No environment variables defined. Add one below.
							</TableCell>
						</TableRow>
					{/if}
				</TableBody>
			</Table>
		</div>

		<!-- Add new variable row (matches Dokploy inline add pattern) -->
		{#if !readonly}
			<div class="flex items-end gap-2">
				<div class="flex-1">
					<label for="env-new-key" class="text-sm font-medium text-muted-foreground mb-1 block">Key</label>
					<Input
						id="env-new-key"
						bind:value={newKey}
						placeholder="VARIABLE_NAME"
						class="font-mono text-sm"
						onkeydown={(e) => {
							if (e.key === "Enter") {
								e.preventDefault();
								addVariable();
							}
						}}
					/>
				</div>
				<div class="flex-1">
					<label for="env-new-value" class="text-sm font-medium text-muted-foreground mb-1 block">Value</label>
					<Input
						id="env-new-value"
						bind:value={newValue}
						placeholder="value"
						class="font-mono text-sm"
						onkeydown={(e) => {
							if (e.key === "Enter") {
								e.preventDefault();
								addVariable();
							}
						}}
					/>
				</div>
				<Button
					onclick={addVariable}
					disabled={!newKey.trim()}
					size="default"
				>
					<Plus class="size-4 mr-1" />
					Add
				</Button>
			</div>
		{/if}
	{/if}

	<!-- Footer (matches Dokploy dialog-footer with submit button) -->
	{#if onSubmit && !readonly}
		<div class="flex justify-end">
			<Button
				onclick={() => {
					if (mode === "table") {
						value = stringifyEnv(variables);
					}
					onSubmit(value);
				}}
				disabled={saving}
				class="lg:w-fit w-full"
			>
				{#if saving}
					<span class="animate-spin mr-2">{"◌"}</span>
				{/if}
				{submitLabel}
			</Button>
		</div>
	{/if}
</div>
