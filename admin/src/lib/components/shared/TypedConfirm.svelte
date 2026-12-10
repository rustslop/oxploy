<script lang="ts">
	import type { Snippet } from "svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";

	// An action that cannot be undone runs only after `expected` has been typed.
	let {
		open,
		title,
		description,
		expected,
		confirmLabel = "Confirm",
		pending = false,
		error = null,
		children,
		onconfirm,
		onopenchange,
	}: {
		open: boolean;
		title: string;
		description: string;
		/** What has to be typed before the action can be confirmed. */
		expected: string;
		confirmLabel?: string;
		pending?: boolean;
		/** Why the API refused the action; it stays shown, and the dialog open, so that it can be read. */
		error?: string | null;
		/** A choice the action takes with it, such as what else is deleted. */
		children?: Snippet;
		onconfirm: () => void;
		/** The dialog was closed by its Escape key, its overlay or its Cancel button. */
		onopenchange: (open: boolean) => void;
	} = $props();

	let typed = $state("");
	// Every opening starts empty, also where one action follows another at once.
	$effect(() => {
		void open;
		void expected;
		typed = "";
	});
</script>

<Dialog {open} onOpenChange={onopenchange}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>{title}</DialogTitle>
			<DialogDescription>
				{description} Type <span class="font-medium text-foreground">{expected}</span> to confirm.
			</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<Input placeholder="Type it to confirm" bind:value={typed} aria-label="Type {expected} to confirm" />
		</div>
		{@render children?.()}
		{#if error}
			<p role="alert" class="text-sm text-destructive">{error}</p>
		{/if}
		<DialogFooter>
			<Button variant="outline" disabled={pending} onclick={() => onopenchange(false)}>Cancel</Button>
			<Button variant="destructive" disabled={pending || typed !== expected} onclick={onconfirm}>
				{pending ? "Working…" : confirmLabel}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
