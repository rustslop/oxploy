<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/advanced/add-command.tsx

  Override the default Docker command for a compose service.
  Shows a warning alert about potential deployment stability impact.

  Visual parity: matches Dokploy's AddCommandCompose exactly — same
  Card with "Run Command" title, same warning AlertBlock, same Input
  for custom command with default command description, same Save button.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import {
		useCompose,
		useDefaultCommand,
		useUpdateCompose,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface AddCommandComposeProps {
		/** Compose service ID */
		composeId: string;
	}

	let { composeId }: AddCommandComposeProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useCompose(composeId);
	const { data: defaultCommand } = useDefaultCommand(composeId);
	const updateMutation = useUpdateCompose();

	// ── State ────────────────────────────────────────────────────────────

	let command = $state("");

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data?.command) {
			command = data.command || "";
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit() {
		await updateMutation.mutate({
			compose_id: composeId,
			command,
		});
		if (updateMutation.isSuccess) {
			toast.success("Command Updated");
			await refetch();
		} else if (updateMutation.isError) {
			toast.error("Error updating the command");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's AddCommandCompose exactly.
  Card with Run Command title, warning AlertBlock, form with command input.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row justify-between">
		<div>
			<CardTitle class="text-xl">Run Command</CardTitle>
			<CardDescription>
				Override a custom command to the compose file
			</CardDescription>
		</div>
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		<form
			onsubmit|preventDefault={handleSubmit}
			class="grid w-full gap-4"
		>
			<AlertBlock type="warning">
				Modifying the default command may affect deployment stability,
				impacting logs and monitoring. Proceed carefully and test
				thoroughly. By default, the command starts with
				<strong>docker</strong>.
			</AlertBlock>

			<div class="flex flex-col gap-4">
				<div class="flex flex-col gap-2">
					<label class="text-sm font-medium" for="compose-command">Command</label>
					<Input
						id="compose-command"
						placeholder="Custom command"
						bind:value={command}
					/>
					<p class="text-sm text-muted-foreground">
						Default Command ({defaultCommand ?? "docker"})
					</p>
				</div>
			</div>

			<div class="flex justify-end">
				<Button
					type="submit"
					class="w-fit"
					disabled={updateMutation.isPending}
				>
					{#if updateMutation.isPending}
						<span class="animate-spin mr-2">{"◌"}</span>
					{/if}
					Save
				</Button>
			</div>
		</form>
	</CardContent>
</Card>
