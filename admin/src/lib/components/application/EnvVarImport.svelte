<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/project/environment-variables.tsx
  //! (import from .env file pattern)

  Import dialog for loading environment variables from a .env file.
  Supports drag-and-drop and file picker, parses the file content,
  and merges or replaces existing variables.

  Visual parity: matches Dokploy's dialog-based import pattern -- same
  Dialog structure with header, description, DropZone, merge/replace
  toggle buttons, and footer with Cancel/Import buttons.

  Props:
    open -- controlled dialog open state (bindable)
    existingKeys -- set of current variable keys (for merge conflict detection)
    onimport -- callback with parsed variables and merge strategy
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Upload from "@lucide/svelte/icons/upload";
	import FileText from "@lucide/svelte/icons/file-text";
	import AlertTriangle from "@lucide/svelte/icons/alert-triangle";
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { Badge } from "$lib/components/ui/badge";
	import DropZone from "$lib/components/shared/DropZone.svelte";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import type { EnvVariable } from "$lib/components/shared/EnvEditor.svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** Strategy for handling key conflicts during import */
	export type ImportStrategy = "merge" | "replace";

	/** Parsed import result */
	export interface ImportResult {
		/** Parsed environment variables */
		variables: EnvVariable[];
		/** Merge strategy selected by user */
		strategy: ImportStrategy;
		/** Keys that would be overwritten (merge mode) */
		conflictingKeys: string[];
	}

	export interface EnvVarImportProps {
		/** Whether the dialog is open (bindable) */
		open?: boolean;
		/** Set of existing variable keys for conflict detection */
		existingKeys?: Set<string>;
		/** Callback with parsed import result */
		onimport: (result: ImportResult) => void;
		/** Dialog trigger content */
		children: Snippet;
	}

	let {
		open = $bindable(false),
		existingKeys = new Set(),
		onimport,
		children,
	}: EnvVarImportProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let strategy = $state<ImportStrategy>("merge");
	let parsedVariables = $state<EnvVariable[]>([]);
	let fileName = $state<string | null>(null);
	let parseError = $state<string | null>(null);

	// ── Derived ──────────────────────────────────────────────────────────

	let conflictingKeys = $derived(
		parsedVariables
			.filter((v) => !v.commented && existingKeys.has(v.key))
			.map((v) => v.key),
	);

	let hasConflicts = $derived(conflictingKeys.length > 0);

	let canImport = $derived(
		parsedVariables.length > 0 && !parseError,
	);

	let activeCount = $derived(
		parsedVariables.filter((v) => !v.commented).length,
	);

	let commentedCount = $derived(
		parsedVariables.filter((v) => v.commented).length,
	);

	// ── .env Parsing ─────────────────────────────────────────────────────

	function parseEnvFile(text: string): EnvVariable[] {
		const result: EnvVariable[] = [];
		const lines = text.split("\n");

		for (const line of lines) {
			const trimmed = line.trim();
			if (!trimmed) continue;

			// Comment lines
			if (trimmed.startsWith("#")) {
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
			if (
				(val.startsWith('"') && val.endsWith('"')) ||
				(val.startsWith("'") && val.endsWith("'"))
			) {
				val = val.slice(1, -1);
			}

			result.push({ key, value: val.trim() });
		}

		return result;
	}

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleFileChange(files: FileList | null) {
		parseError = null;
		parsedVariables = [];
		fileName = null;

		if (!files || files.length === 0) return;

		const file = files[0];
		fileName = file.name;

		file
			.text()
			.then((text) => {
				const parsed = parseEnvFile(text);
				if (parsed.length === 0) {
					parseError = "No valid environment variables found in the file.";
					return;
				}
				parsedVariables = parsed;
			})
			.catch(() => {
				parseError = "Failed to read the file. Please try again.";
			});
	}

	function handleImport() {
		if (!canImport) return;

		onimport({
			variables: parsedVariables,
			strategy,
			conflictingKeys,
		});

		toast.success(
			strategy === "merge"
				? `Merged ${activeCount} variables successfully`
				: `Replaced with ${activeCount} variables successfully`,
		);

		resetAndClose();
	}

	function resetAndClose() {
		parsedVariables = [];
		fileName = null;
		parseError = null;
		strategy = "merge";
		open = false;
	}

	function handleOpenChange(value: boolean) {
		open = value;
		if (!value) {
			resetAndClose();
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's dialog-based import pattern exactly.
  Dialog with "Import Environment Variables" title, same sm:max-w-lg sizing,
  same DropZone with FolderIcon, same file name display, same merge/replace
  toggle buttons, same conflict warning alert, same footer buttons.
-->
<Dialog bind:open onOpenChange={handleOpenChange}>
	<DialogTrigger>
		{@render children()}
	</DialogTrigger>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Import Environment Variables</DialogTitle>
			<DialogDescription>
				Upload a .env file to import environment variables. Variables
				will be parsed and added to your configuration.
			</DialogDescription>
		</DialogHeader>

		<div class="flex flex-col gap-4">
			<!-- Error alert -->
			{#if parseError}
				<AlertBlock type="error">{parseError}</AlertBlock>
			{/if}

			<!-- Drop zone for file upload -->
			{#if !fileName}
				<DropZone
					dropMessage="Drop a .env file here or click to browse"
					accept=".env,.txt"
					onChange={handleFileChange}
				/>
			{:else}
				<!-- File loaded indicator -->
				<div class="flex items-center gap-3 p-4 border rounded-lg bg-muted/20">
					<FileText class="size-5 text-muted-foreground shrink-0" />
					<div class="flex-1 min-w-0">
						<p class="text-sm font-medium truncate">{fileName}</p>
						<p class="text-xs text-muted-foreground">
							{activeCount} active
							{#if commentedCount > 0}
								, {commentedCount} commented
							{/if}
						</p>
					</div>
					<Button
						variant="ghost"
						size="sm"
						onclick={() => {
							parsedVariables = [];
							fileName = null;
							parseError = null;
						}}
					>
						Change
					</Button>
				</div>

				<!-- Import strategy -->
				{#if hasConflicts}
					<div class="flex flex-col gap-3">
						<AlertBlock type="warning">
							<div class="flex items-center gap-2">
								<AlertTriangle class="size-4 shrink-0" />
								<span>
									{conflictingKeys.length} variable(s) already exist:
								</span>
							</div>
							<div class="flex flex-wrap gap-1 mt-2">
								{#each conflictingKeys.slice(0, 10) as key}
									<Badge variant="outline" class="text-xs font-mono">
										{key}
									</Badge>
								{/each}
								{#if conflictingKeys.length > 10}
									<Badge variant="outline" class="text-xs">
										+{conflictingKeys.length - 10} more
									</Badge>
								{/if}
							</div>
						</AlertBlock>

						<div class="flex flex-col gap-2">
							<Button
								variant={strategy === "merge" ? "default" : "outline"}
								size="sm"
								class="justify-start h-auto py-2"
								onclick={() => (strategy = "merge")}
							>
								<span class="font-medium">Merge</span>
								<span class="text-muted-foreground ml-1">
									-- Keep existing, overwrite duplicates
								</span>
							</Button>
							<Button
								variant={strategy === "replace" ? "default" : "outline"}
								size="sm"
								class="justify-start h-auto py-2"
								onclick={() => (strategy = "replace")}
							>
								<span class="font-medium">Replace all</span>
								<span class="text-muted-foreground ml-1">
									-- Remove existing, use imported only
								</span>
							</Button>
						</div>
					</div>
				{/if}
			{/if}
		</div>

		<DialogFooter>
			<Button variant="outline" onclick={resetAndClose}>
				Cancel
			</Button>
			<Button onclick={handleImport} disabled={!canImport}>
				<Upload class="size-4 mr-1" />
				Import {parsedVariables.length > 0 ? `(${activeCount})` : ""}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
