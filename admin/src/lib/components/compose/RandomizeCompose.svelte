<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/general/randomize-compose.tsx

  Experimental compose randomization panel. Adds a suffix to compose
  resources (volumes, networks, services, configs, secrets) to avoid
  conflicts when deploying the same compose multiple times.

  Visual parity: matches Dokploy's RandomizeCompose exactly — same
  DialogHeader with title/description, same bullet list of randomized
  resources, same AlertBlock info, same suffix input + Apply switch,
  same Save/Random buttons, same read-only CodeEditor preview.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import AlertTriangle from "@lucide/svelte/icons/alert-triangle";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Switch } from "$lib/components/ui/switch";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import {
		useCompose,
		useUpdateCompose,
		useRandomizeCompose,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface RandomizeComposeProps {
		/** Compose service ID */
		composeId: string;
	}

	let { composeId }: RandomizeComposeProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useCompose(composeId);
	const updateMutation = useUpdateCompose();
	const randomizeMutation = useRandomizeCompose();

	// ── State ────────────────────────────────────────────────────────────

	let suffix = $state("");
	let randomize = $state(false);
	let previewCompose = $state("");

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data) {
			suffix = data.suffix || "";
			randomize = data.randomize || false;
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit() {
		await updateMutation.mutate({
			compose_id: composeId,
			suffix: suffix || "",
			randomize: randomize || false,
		});
		if (updateMutation.isSuccess) {
			await handleRandomize();
			await refetch();
			toast.success("Compose updated");
		} else if (updateMutation.isError) {
			toast.error("Error randomizing the compose");
		}
	}

	async function handleRandomize() {
		await randomizeMutation.mutate({
			compose_id: composeId,
			suffix,
		});
		if (randomizeMutation.isSuccess && randomizeMutation.data !== undefined) {
			previewCompose = randomizeMutation.data as unknown as string;
		} else if (randomizeMutation.isError) {
			toast.error("Error generating random preview");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's RandomizeCompose exactly.
  DialogHeader, info text with bullet list, AlertBlock info, form with
  suffix input + apply switch, Save/Random buttons, read-only CodeEditor.
-->
<div class="w-full">
	<div class="flex flex-col gap-2">
		<h2 class="text-lg font-semibold">Randomize Compose (Experimental)</h2>
		<p class="text-sm text-muted-foreground">
			Use this in case you want to deploy the same compose file and you have
			conflicts with some property like volumes, networks, etc.
		</p>
	</div>

	<div class="text-sm text-muted-foreground flex flex-col gap-2 mt-4">
		<span>
			This will randomize the compose file and will add a suffix to the
			property to avoid conflicts
		</span>
		<ul class="list-disc list-inside">
			<li>volumes</li>
			<li>networks</li>
			<li>services</li>
			<li>configs</li>
			<li>secrets</li>
		</ul>
		<AlertBlock type="info">
			When you activate this option, we will include a env `COMPOSE_PREFIX`
			variable to the compose file so you can use it in your compose file.
		</AlertBlock>
	</div>

	{#if randomizeMutation.error}
		<AlertBlock type="error">{randomizeMutation.error}</AlertBlock>
	{/if}

	<form
		onsubmit|preventDefault={handleSubmit}
		class="grid w-full gap-4 mt-4"
	>
		{#if randomizeMutation.error}
			<div class="flex flex-row gap-4 rounded-lg items-center bg-red-50 p-2 dark:bg-red-950">
				<AlertTriangle class="text-red-600 dark:text-red-400" />
				<span class="text-sm text-red-600 dark:text-red-400">
					{randomizeMutation.error}
				</span>
			</div>
		{/if}

		<div class="flex flex-col lg:flex-col gap-4 w-full">
			<div>
				<div class="flex flex-col justify-center max-sm:items-center w-full mt-4">
					<label class="text-sm font-medium mb-2" for="suffix">Suffix</label>
					<Input
						id="suffix"
						placeholder="Enter a suffix (Optional, example: prod)"
						bind:value={suffix}
					/>
				</div>

				<div class="mt-4 flex flex-row items-center justify-between rounded-lg border p-3 shadow-sm">
					<div class="space-y-0.5">
						<label class="text-sm font-medium">Apply Randomize</label>
						<p class="text-sm text-muted-foreground">
							Apply randomize to the compose file.
						</p>
					</div>
					<Switch bind:checked={randomize} />
				</div>
			</div>

			<div class="flex flex-col lg:flex-row gap-4 w-full items-end justify-end">
				<Button
					type="submit"
					class="lg:w-fit"
				>
					Save
				</Button>
				<Button
					type="button"
					variant="secondary"
					onclick={handleRandomize}
					class="lg:w-fit"
				>
					Random
				</Button>
			</div>
		</div>

		<pre>
			<CodeEditor
				value={previewCompose || ""}
				language="yaml"
				readonly={true}
				minHeight="500px"
			/>
		</pre>
	</form>
</div>
