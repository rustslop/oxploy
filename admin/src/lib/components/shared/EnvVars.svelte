<script lang="ts">
	import EnvVarsTable from "./EnvVarsTable.svelte";
	import SecretManagerLink from "./SecretManagerLink.svelte";
	import type { VariableScope } from "$lib/api/client";

	// The variables of a resource, one by one, with the secret manager it is linked to. An
	// application has a second set, the preview overlay of its preview deployments.
	let {
		scope,
		id,
		onwritten,
	}: {
		scope: VariableScope;
		id: string;
		/** A write changed the environment of an application or of a compose. */
		onwritten?: () => void;
	} = $props();

	const isApplication = $derived(scope === "applications");
	const hasRepository = $derived(scope === "applications" || scope === "compose");

	let preview = $state(false);
	// Counted up when something else changed the variables, so the table is read again.
	let revision = $state(0);
</script>

<div class="flex flex-col gap-4">
	{#if hasRepository}
		<SecretManagerLink scope={scope as "applications" | "compose"} {id} onimported={() => (revision += 1)} />
	{/if}

	{#if isApplication}
		<label class="inline-flex items-center gap-2 text-sm">
			<input type="checkbox" class="accent-primary" bind:checked={preview} />
			The variables of preview deployments
		</label>
	{/if}

	{#key `${preview}:${revision}`}
		<EnvVarsTable {scope} {id} {preview} {onwritten} />
	{/key}
</div>
