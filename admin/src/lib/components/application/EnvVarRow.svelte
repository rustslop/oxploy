<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/secrets.tsx
  //! and: dokploy/apps/dokploy/components/dashboard/application/environment/show.tsx

  Individual environment variable row with key, value, visibility toggle,
  comment/uncomment toggle, and delete action.

  Visual parity: matches Dokploy's env var row within the Secrets component
  exactly — same Table row layout, same font-mono inputs, same ghost icon
  buttons for eye/eyeOff and trash actions, same hover states, same muted
  styling for commented-out variables.

  Props:
    envVar — the environment variable object
    index — position index in the list
    readonly — whether editing is disabled
    onchange — callback when key or value changes
    ondelete — callback when the row is deleted
    ontogglecomment — callback when the variable is commented/uncommented
-->
<script lang="ts">
	import Eye from "@lucide/svelte/icons/eye";
	import EyeOff from "@lucide/svelte/icons/eye-off";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Badge } from "$lib/components/ui/badge";
	import {
		TableCell,
		TableRow,
	} from "$lib/components/ui/table";
	import type { EnvVariable } from "$lib/components/shared/EnvEditor.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface EnvVarRowProps {
		/** The environment variable to display */
		envVar: EnvVariable;
		/** Position index in the list */
		index: number;
		/** Whether editing is disabled */
		readonly?: boolean;
		/** Called when key or value is changed */
		onchange: (index: number, field: "key" | "value", value: string) => void;
		/** Called when delete is triggered */
		ondelete: (index: number) => void;
		/** Called when comment toggle is triggered */
		ontogglecomment: (index: number) => void;
	}

	let {
		envVar,
		index,
		readonly = false,
		onchange,
		ondelete,
		ontogglecomment,
	}: EnvVarRowProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let valueHidden = $state(true);

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleKeyChange(e: Event) {
		const target = e.target as HTMLInputElement;
		onchange(index, "key", target.value);
	}

	function handleValueChange(e: Event) {
		const target = e.target as HTMLInputElement;
		onchange(index, "value", target.value);
	}

	function handleToggleVisibility() {
		valueHidden = !valueHidden;
	}

	function handleDelete() {
		ondelete(index);
	}

	function handleToggleComment() {
		ontogglecomment(index);
	}
</script>

<!--
  Visual parity: matches Dokploy's env var row within Secrets component exactly.
  TableRow with hover:bg-muted/40 transition, opacity-50 for commented vars.
  Key cell: optional # badge + font-mono Input.
  Value cell: password/text Input + eye/eyeOff ghost button.
  Actions cell: comment toggle + delete button.
-->
<TableRow class={cn("hover:bg-muted/40 transition-colors", envVar.commented && "opacity-50")}>
	<!-- Key column -->
	<TableCell>
		<div class="flex items-center gap-2">
			{#if envVar.commented}
				<Badge variant="outline" class="text-xs shrink-0">#</Badge>
			{/if}
			<Input
				value={envVar.key}
				onchange={handleKeyChange}
				disabled={readonly || envVar.commented}
				class="font-mono text-sm h-8"
				placeholder="VARIABLE_NAME"
			/>
		</div>
	</TableCell>

	<!-- Value column -->
	<TableCell>
		<div class="flex items-center gap-1">
			<Input
				type={valueHidden ? "password" : "text"}
				value={envVar.value}
				onchange={handleValueChange}
				disabled={readonly || envVar.commented}
				class="font-mono text-sm h-8"
				placeholder="value"
			/>
			<Button
				variant="ghost"
				size="icon"
				class="size-8 shrink-0"
				onclick={handleToggleVisibility}
				disabled={readonly}
				title={valueHidden ? "Show value" : "Hide value"}
			>
				{#if valueHidden}
					<EyeOff class="size-4 text-muted-foreground" />
				{:else}
					<Eye class="size-4 text-muted-foreground" />
				{/if}
			</Button>
		</div>
	</TableCell>

	<!-- Actions column -->
	<TableCell class="text-right">
		<div class="flex items-center justify-end gap-1">
			<Button
				variant="ghost"
				size="icon"
				class="size-8"
				onclick={handleToggleComment}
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
				onclick={handleDelete}
				disabled={readonly}
				title="Remove"
			>
				<Trash2 class="size-4 text-destructive" />
			</Button>
		</div>
	</TableCell>
</TableRow>
