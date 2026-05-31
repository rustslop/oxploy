<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/volumes/show-volumes.tsx
  //!   (per-mount row rendering)

  Displays a single volume mount entry with its type, details, and edit/delete actions.
  Visual parity: matches Dokploy's mount row exactly — same flex layout with
  border rounded-lg p-4, same grid grid-cols-1 sm:grid-cols-2 md:grid-cols-4
  for mount details, same ghost icon buttons for edit/delete with hover colors.

  Props:
    mount      — the Mount object to display
    serviceType — the parent service type (to control field visibility)
    onedit     — callback when edit is requested
    ondelete   — callback when delete is requested
    isDeleting — whether a delete is in progress
-->
<script lang="ts">
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import type { Mount, MountServiceType } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface VolumeMountProps {
		/** The mount record to display */
		mount: Mount;
		/** Parent service type — controls which fields are shown */
		serviceType: MountServiceType;
		/** Called when the user clicks the edit button */
		onedit: (mount: Mount) => void;
		/** Called when the user confirms deletion */
		ondelete: (mount: Mount) => void;
		/** Whether a delete operation is in progress */
		isDeleting?: boolean;
		/** Whether the user has permission to create/edit */
		canEdit?: boolean;
		/** Whether the user has permission to delete */
		canDelete?: boolean;
	}

	let {
		mount,
		serviceType,
		onedit,
		ondelete,
		isDeleting = false,
		canEdit = true,
		canDelete = true,
	}: VolumeMountProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's mount row exactly.
  Border rounded-lg p-4, flex-col sm:flex-row layout.
  Grid grid-cols-1 sm:grid-cols-2 md:grid-cols-4 for details.
  Ghost icon buttons with hover:bg-red-500/10 and hover:bg-blue-500/10.
-->
<div
	class="flex w-full flex-col sm:flex-row sm:items-center justify-between gap-4 sm:gap-10 border rounded-lg p-4"
>
	<!-- Mount details grid -->
	<div class="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-4 flex-col gap-4 sm:gap-8">
		<!-- Mount Type -->
		<div class="flex flex-col gap-1">
			<span class="font-medium">Mount Type</span>
			<span class="text-sm text-muted-foreground">
				{mount.mount_type.toUpperCase()}
			</span>
		</div>

		<!-- Volume Name (only for volume type) -->
		{#if mount.mount_type === "volume"}
			<div class="flex flex-col gap-1">
				<span class="font-medium">Volume Name</span>
				<span class="text-sm text-muted-foreground">
					{mount.volume_name ?? "—"}
				</span>
			</div>
		{/if}

		<!-- Content (only for file type) -->
		{#if mount.mount_type === "file"}
			<div class="flex flex-col gap-1">
				<span class="font-medium">Content</span>
				<span class="text-sm text-muted-foreground line-clamp-[10] whitespace-break-spaces">
					{mount.content ?? "—"}
				</span>
			</div>
		{/if}

		<!-- Host Path (only for bind type) -->
		{#if mount.mount_type === "bind"}
			<div class="flex flex-col gap-1">
				<span class="font-medium">Host Path</span>
				<span class="text-sm text-muted-foreground">
					{mount.host_path ?? "—"}
				</span>
			</div>
		{/if}

		<!-- File Path (only for file type) -->
		{#if mount.mount_type === "file"}
			<div class="flex flex-col gap-1">
				<span class="font-medium">File Path</span>
				<span class="text-sm text-muted-foreground">
					{mount.file_path ?? "—"}
				</span>
			</div>
		{/if}

		<!-- Mount Path (hidden for compose) -->
		{#if serviceType !== "compose"}
			<div class="flex flex-col gap-1">
				<span class="font-medium">Mount Path</span>
				<span class="text-sm text-muted-foreground">
					{mount.mount_path}
				</span>
			</div>
		{/if}
	</div>

	<!-- Action buttons -->
	<div class="flex flex-row gap-1">
		{#if canEdit}
			<button
				type="button"
				class="group inline-flex size-9 items-center justify-center rounded-md hover:bg-blue-500/10"
				title="Edit mount"
				onclick={() => onedit(mount)}
			>
				<svg
					xmlns="http://www.w3.org/2000/svg"
					width="14"
					height="14"
					viewBox="0 0 24 24"
					fill="none"
					stroke="currentColor"
					stroke-width="2"
					stroke-linecap="round"
					stroke-linejoin="round"
					class="text-primary group-hover:text-blue-500"
				>
					<path d="M12 20h9" /><path d="M16.376 3.622a1 1 0 0 1 3.002 3.002L7.368 18.635a2 2 0 0 1-.855.506l-2.872.838a.5.5 0 0 1-.62-.62l.838-2.872a2 2 0 0 1 .506-.854z" /><path d="m15 5 3 3" />
				</svg>
			</button>
		{/if}

		{#if canDelete}
			<button
				type="button"
				class="group inline-flex size-9 items-center justify-center rounded-md hover:bg-red-500/10"
				title="Delete mount"
				disabled={isDeleting}
				onclick={() => ondelete(mount)}
			>
				<Trash2 class="size-4 text-primary group-hover:text-red-500" />
			</button>
		{/if}
	</div>
</div>
