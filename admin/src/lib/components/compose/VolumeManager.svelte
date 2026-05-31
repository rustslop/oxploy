<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/volumes/show-volumes.tsx
  //!   (used in compose context via: <ShowVolumes id={composeId} type="compose" />)

  Card listing all volume mounts for a Compose service, with empty state and
  add/edit/delete functionality. Wraps the shared VolumeList component with
  compose-specific defaults.

  Visual parity: matches Dokploy's ShowVolumes with type="compose" exactly —
  same Card bg-background, same flex-row CardHeader with title/description + Add button,
  same empty state with Package icon, same AlertBlock warning about redeploying,
  same mount row rendering with edit/delete actions.

  Props:
    composeId  — the compose service ID
    canRead    — whether user has read permission
    canCreate  — whether user has create permission
    canDelete  — whether user has delete permission
-->
<script lang="ts">
	import VolumeList from "$lib/components/application/VolumeList.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface VolumeManagerProps {
		/** Compose service ID to load mounts for */
		composeId: string;
		/** Whether user has read permission */
		canRead?: boolean;
		/** Whether user has create permission */
		canCreate?: boolean;
		/** Whether user has delete permission */
		canDelete?: boolean;
	}

	let {
		composeId,
		canRead = true,
		canCreate = true,
		canDelete = true,
	}: VolumeManagerProps = $props();
</script>

<!--
  Visual parity: delegates to the shared VolumeList which matches Dokploy's
  ShowVolumes exactly. Passes serviceType="compose" so that:
  - Only "file" mount type is available (bind/volume hidden)
  - Mount path field is hidden
  - Default mount path is "/"
-->
<VolumeList
	serviceId={composeId}
	serviceType="compose"
	{canRead}
	{canCreate}
	{canDelete}
/>
