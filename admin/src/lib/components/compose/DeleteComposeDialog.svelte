<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/delete-service.tsx (compose variant)

  Confirmation dialog for deleting a compose service. Requires typing
  the exact "name/appName" to confirm. Optionally deletes volumes.

  Visual parity: matches Dokploy's DeleteService (compose variant) exactly —
  same ghost button with Trash2 icon, same sm:max-w-lg dialog,
  same Badge with copy-to-clipboard for the confirmation name, same
  checkbox for deleting volumes, same destructive Confirm button.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import Copy from "@lucide/svelte/icons/copy";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Badge } from "$lib/components/ui/badge";
	import { Checkbox } from "$lib/components/ui/checkbox";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import {
		useCompose,
		useDeleteCompose,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DeleteComposeDialogProps {
		/** Compose service ID */
		composeId: string;
		/** Whether user has delete permission */
		canDelete?: boolean;
		/** Called after successful deletion, for navigation */
		onDeleted?: () => void;
	}

	let {
		composeId,
		canDelete = true,
		onDeleted,
	}: DeleteComposeDialogProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let isOpen = $state(false);
	let confirmationName = $state("");
	let deleteVolumes = $state(false);

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data } = useCompose(composeId);
	const deleteMutation = useDeleteCompose();

	// ── Derived ──────────────────────────────────────────────────────────

	let expectedName = $derived(`${data?.name ?? ""}/${data?.app_name ?? ""}`);
	let isRunning = $derived(data?.compose_status === "running");
	let nameMatches = $derived(confirmationName === expectedName);

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (!isOpen) {
			confirmationName = "";
			deleteVolumes = false;
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleCopyName() {
		if (data?.name && data?.app_name) {
			navigator.clipboard.writeText(`${data.name}/${data.app_name}`);
			toast.success("Copied to clipboard. Be careful!");
		}
	}

	async function handleSubmit() {
		if (!nameMatches) return;

		await deleteMutation.mutate({
			compose_id: composeId,
			delete_volumes: deleteVolumes,
		});
		if (deleteMutation.isSuccess) {
			toast.success("Service deleted successfully");
			isOpen = false;
			onDeleted?.();
		} else if (deleteMutation.isError) {
			toast.error("Error deleting the service");
		}
	}
</script>

{#if canDelete}
	<Dialog bind:open={isOpen}>
		<DialogTrigger asChild>
			<Button
				variant="ghost"
				size="icon"
				class="group hover:bg-red-500/10"
			>
				<Trash2 class="size-4 text-primary group-hover:text-red-500" />
			</Button>
		</DialogTrigger>
		<DialogContent class="sm:max-w-lg">
			<DialogHeader>
				<DialogTitle>Are you absolutely sure?</DialogTitle>
				<DialogDescription>
					This action cannot be undone. This will permanently delete the
					service. If you are sure please enter the service name to delete
					this service.
				</DialogDescription>
			</DialogHeader>

			<div class="grid gap-4">
				<form
					onsubmit|preventDefault={handleSubmit}
					class="grid w-full gap-4"
				>
					<div class="flex flex-col gap-2">
						<label class="flex items-center gap-2 text-sm font-medium" for="delete-confirm">
							<span>
								To confirm, type
								<Badge
									class="p-2 rounded-md ml-1 mr-1 hover:border-primary hover:text-primary-foreground hover:bg-primary hover:cursor-pointer"
									variant="outline"
									role="button"
									tabindex={0}
									onclick={handleCopyName}
									onkeydown={(e) => { if (e.key === "Enter") handleCopyName(); }}
								>
									{expectedName}
									<Copy class="h-4 w-4 ml-1 text-muted-foreground" />
								</Badge>
								in the box below:
							</span>
						</label>
						<Input
							id="delete-confirm"
							placeholder="Enter compose name to confirm"
							bind:value={confirmationName}
						/>
					</div>

					<!-- Delete volumes checkbox -->
					<div class="flex items-center">
						<Checkbox bind:checked={deleteVolumes} id="delete-volumes" />
						<label for="delete-volumes" class="ml-2 text-sm font-medium">
							Delete volumes associated with this compose
						</label>
					</div>
				</form>
			</div>

			{#if isRunning}
				<AlertBlock type="warning" className="w-full mt-5">
					Cannot delete the service while it is running. Please wait for the
					build to finish and then try again.
				</AlertBlock>
			{/if}

			<DialogFooter>
				<Button
					variant="secondary"
					onclick={() => { isOpen = false; }}
				>
					Cancel
				</Button>
				<Button
					variant="destructive"
					disabled={!nameMatches || isRunning || deleteMutation.isPending}
					onclick={handleSubmit}
				>
					{#if deleteMutation.isPending}
						<span class="animate-spin mr-2">{"◌"}</span>
					{/if}
					Confirm
				</Button>
			</DialogFooter>
		</DialogContent>
	</Dialog>
{/if}
