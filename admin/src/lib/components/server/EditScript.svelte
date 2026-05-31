<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/edit-script.tsx
  //!
  //! Dialog for viewing and modifying the server setup script.
  //! Visual parity: matches Dokploy's EditScript exactly:
  //!   - Dialog with "Modify Script" title
  //!   - AlertBlock warning about modifying the script
  //!   - CodeEditor for the shell command
  //!   - Reset + Save buttons in DialogFooter
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import { FileTerminal } from "lucide-svelte";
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
	import { Label } from "$lib/components/ui/label";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface EditScriptProps {
		/** Server ID */
		serverId: string;
	}

	let { serverId }: EditScriptProps = $props();

	// ── State ────────────────────────────────────────────────────────────
	let open = $state(false);
	let command = $state("");

	// ── Queries ──────────────────────────────────────────────────────────
	const serverQuery = useQuery<{
		command?: string;
		serverId: string;
	}>(
		() => apiFetch(`/servers/${serverId}`),
	);

	const defaultCommandQuery = useQuery<string>(
		() => apiFetch(`/servers/${serverId}/default-command`),
	);

	// ── Effects ──────────────────────────────────────────────────────────
	$effect(() => {
		if (serverQuery.data) {
			command = serverQuery.data.command || (defaultCommandQuery.data as string) || "";
		}
	});

	// ── Mutations ────────────────────────────────────────────────────────
	const updateMutation = useMutation<{ command: string }, void>(
		(vars) => apiFetch(`/servers/${serverId}`, {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
		{
			onSuccess: () => {
				toast.success("Script modified successfully");
			},
			onError: (err) => {
				toast.error(err || "Error modifying the script");
			},
		},
	);

	// ── Handlers ─────────────────────────────────────────────────────────
	async function handleSubmit() {
		await updateMutation.mutate({ command });
	}

	function handleReset() {
		command = (defaultCommandQuery.data as string) || "";
	}
</script>

<!--
  Visual parity: matches Dokploy's EditScript dialog exactly.
  Same Dialog structure, same "Modify Script" title, same AlertBlock warning,
  same CodeEditor for shell script, same Reset/Save buttons.
-->
<Dialog bind:open>
	<DialogTrigger>
		<Button variant="outline">
			Modify Script
			<FileTerminal class="size-4 text-muted-foreground" />
		</Button>
	</DialogTrigger>
	<DialogContent class="sm:max-w-5xl overflow-x-hidden">
		<DialogHeader>
			<DialogTitle>Modify Script</DialogTitle>
			<DialogDescription>
				Modify the script which installs everything necessary to deploy
				applications on your server.
			</DialogDescription>
			<AlertBlock type="warning">
				We recommend not modifying this script unless you know what you are doing.
			</AlertBlock>
		</DialogHeader>
		<div class="grid gap-4">
			<div class="flex flex-col gap-2">
				<Label>Command</Label>
				<div class="max-h-[75vh] max-w-[60rem] overflow-y-scroll overflow-x-hidden">
					<CodeEditor
						language="shell"
						value={command}
						onChange={(val: string) => { command = val; }}
						placeholder={`set -e\necho "Hello world"\n`}
					/>
				</div>
			</div>
		</div>
		<DialogFooter class="flex justify-between w-full">
			<Button variant="secondary" onclick={handleReset}>
				Reset
			</Button>
			<Button
				onclick={handleSubmit}
				disabled={updateMutation.isPending}
			>
				{#if updateMutation.isPending}
					Saving...
				{/if}
				Save
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
