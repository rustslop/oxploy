<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/general/compose-file-editor.tsx

  Docker Compose YAML editor with syntax highlighting, YAML validation,
  unsaved changes tracking, and Ctrl+S / Cmd+S keyboard shortcut.

  Visual parity: matches Dokploy's ComposeFileEditor component exactly —
  same title/description header, same CodeEditor wrapper with font-mono,
  same unsaved changes indicator, same Save button placement.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import { Button } from "$lib/components/ui/button";
	import YamlEditor from "$lib/components/shared/YamlEditor.svelte";
	import {
		useCompose,
		useUpdateCompose,
		useFetchSourceType,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ComposeEditorProps {
		/** Compose service ID */
		composeId: string;
		/** Whether the user has permission to update (service.create) */
		canUpdate?: boolean;
	}

	let {
		composeId,
		canUpdate = true,
	}: ComposeEditorProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useCompose(composeId);
	const updateMutation = useUpdateCompose();
	const fetchSourceMutation = useFetchSourceType();

	// ── State ────────────────────────────────────────────────────────────

	let editorValue = $state("");
	let hasUnsavedChanges = $state(false);

	// ── Derived ──────────────────────────────────────────────────────────

	let originalValue = $derived(data?.compose_file ?? "");

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data?.compose_file !== undefined) {
			editorValue = data.compose_file || "";
		}
	});

	$effect(() => {
		hasUnsavedChanges = editorValue !== originalValue;
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSave(value: string) {
		await updateMutation.mutate({
			compose_id: composeId,
			compose_file: value,
			compose_path: "./docker-compose.yml",
			source_type: "raw",
		});
		if (updateMutation.isSuccess) {
			toast.success("Compose config Updated");
			await refetch();
			await fetchSourceMutation.mutate({ compose_id: composeId });
		} else if (updateMutation.isError) {
			toast.error("Error updating the Compose config");
		}
	}

	async function handleSaveShortcut(value: string) {
		await handleSave(value);
	}
</script>

<!--
  Visual parity: matches Dokploy's ComposeFileEditor layout exactly.
  w-full flex flex-col gap-4 — title/description row — form with CodeEditor —
  footer with Save button.
-->
<YamlEditor
	bind:value={editorValue}
	title="Compose File"
	description="Configure your Docker Compose file for this service."
	{hasUnsavedChanges}
	placeholder={`version: '3'
services:
  web:
    image: nginx
    ports:
      - "80:80"
`}
	minHeight="400px"
	wrapperClassName="compose-file-editor"
	class="font-mono"
	onSubmit={canUpdate ? handleSave : undefined}
	onSaveShortcut={canUpdate ? handleSaveShortcut : undefined}
	saving={updateMutation.isPending}
	submitLabel="Save"
	error={updateMutation.error}
/>
