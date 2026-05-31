<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/volumes/show-volumes.tsx

  Card listing all volume mounts for a service, with empty state and
  add/edit/delete functionality.
  Visual parity: matches Dokploy's ShowVolumes exactly — same Card with
  bg-background, same flex-row CardHeader with title/description + Add button,
  same empty state with Package icon, same AlertBlock warning about redeploying,
  same mount row rendering with edit/delete actions.

  Props:
    serviceId   — the parent service ID
    serviceType — the parent service type (application, compose, etc.)
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Package from "@lucide/svelte/icons/package";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import VolumeMount from "$lib/components/application/VolumeMount.svelte";
	import VolumeForm from "$lib/components/application/VolumeForm.svelte";
	import {
		mountsApi,
		type Mount,
		type MountServiceType,
	} from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface VolumeListProps {
		/** Service ID to load mounts for */
		serviceId: string;
		/** Service type — controls which mount types and fields are available */
		serviceType: MountServiceType;
		/** Whether user has read permission */
		canRead?: boolean;
		/** Whether user has create permission */
		canCreate?: boolean;
		/** Whether user has delete permission */
		canDelete?: boolean;
	}

	let {
		serviceId,
		serviceType,
		canRead = true,
		canCreate = true,
		canDelete = true,
	}: VolumeListProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useQuery<Mount[]>(
		() => mountsApi.list(serviceId),
	);

	const deleteMutation = useMutation<string, void>(
		(id) => mountsApi.delete(id).then(() => {}),
		{
			onSuccess: () => {
				toast.success("Volume deleted successfully");
				refetch();
			},
			onError: () => {
				toast.error("Error deleting volume");
			},
		},
	);

	// ── Edit state ───────────────────────────────────────────────────────

	let editMount = $state<Mount | null>(null);
	let editDialogOpen = $state(false);

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleEdit(mount: Mount) {
		editMount = mount;
		editDialogOpen = true;
	}

	function handleDelete(mount: Mount) {
		deleteMutation.mutate(mount.id);
	}

	// ── Derived ──────────────────────────────────────────────────────────

	let showContent = $derived(canRead);
</script>

{#if showContent}
<!--
  Visual parity: matches Dokploy's ShowVolumes exactly.
  Card bg-background with flex-row CardHeader for title + Add button.
  Empty state: Package icon + text + Add button, centered.
  Non-empty: AlertBlock warning + mount rows.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row justify-between flex-wrap gap-4">
		<div>
			<CardTitle class="text-xl">Volumes</CardTitle>
			<CardDescription>
				If you want to persist data in this service use the following config
				to setup the volumes
			</CardDescription>
		</div>

		{#if canCreate && data && data.length > 0}
			<VolumeForm
				mode="add"
				{serviceId}
				{serviceType}
				onsuccess={refetch}
			>
				<Button>Add Volume</Button>
			</VolumeForm>
		{/if}
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		{#if data === null}
			<!-- Loading -->
			<div class="flex items-center justify-center py-8">
				<Spinner />
			</div>
		{:else if data.length === 0}
			<!-- Empty state -->
			<div class="flex w-full flex-col items-center justify-center gap-3 pt-10">
				<Package class="size-8 text-muted-foreground" />
				<span class="text-base text-muted-foreground">
					No volumes/mounts configured
				</span>
				{#if canCreate}
					<VolumeForm
						mode="add"
						{serviceId}
						{serviceType}
						onsuccess={refetch}
					>
						<Button>Add Volume</Button>
					</VolumeForm>
				{/if}
			</div>
		{:else}
			<!-- Mounts list -->
			<div class="flex flex-col pt-2 gap-4">
				<AlertBlock type="warning">
					Please remember to click Redeploy after adding, editing, or
					deleting a mount to apply the changes.
				</AlertBlock>
				<div class="flex flex-col gap-6">
					{#each data as mount (mount.id)}
						<VolumeMount
							{mount}
							{serviceType}
							onedit={handleEdit}
							ondelete={handleDelete}
							isDeleting={deleteMutation.isPending}
							canEdit={canCreate}
							canDelete={canDelete}
						/>
					{/each}
				</div>
			</div>
		{/if}
	</CardContent>
</Card>

<!-- Edit dialog (rendered once, controlled via state) -->
{#if editMount}
	<VolumeForm
		mode="edit"
		{serviceId}
		{serviceType}
		mount={editMount}
		bind:open={editDialogOpen}
		onsuccess={() => {
			refetch();
			editMount = null;
		}}
	/>
{/if}
{/if}
