<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/volumes/add-volumes.tsx
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/volumes/update-volume.tsx
  //!   (compose variant — only file mount type available, no bind/volume, no mount path field)

  Dialog form for adding or editing a file mount entry for a Compose service.
  In the compose context, only "file" mount type is available. The mount path
  defaults to "/" and the field is hidden.

  Visual parity: matches Dokploy's AddVolumes/UpdateVolume with
  serviceType="compose" exactly — same Dialog with sm:max-w-3xl, same
  RadioGroup (only File Mount card shown, full-width col-span-3), same
  CodeEditor for file content, same file path input, same footer button,
  same AlertBlock for file update warning.

  Props:
    mode        — "add" or "edit"
    composeId   — the parent compose service ID
    mount       — existing mount data (required for edit mode)
    open        — bindable dialog open state
    onsuccess   — callback after successful create/update
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import PlusIcon from "@lucide/svelte/icons/plus";
	import { cn } from "$lib/utils.js";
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
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { RadioGroup, RadioGroupItem } from "$lib/components/ui/radio-group";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import {
		mountsApi,
		type Mount,
		type MountType,
		type CreateMountBody,
		type UpdateMountBody,
	} from "$lib/api/client";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface VolumeFormProps {
		/** "add" to create a new mount, "edit" to update an existing one */
		mode: "add" | "edit";
		/** Parent compose service ID */
		composeId: string;
		/** Existing mount (required for edit mode) */
		mount?: Mount | null;
		/** Bindable open state */
		open?: boolean;
		/** Callback after successful create/update */
		onsuccess?: () => void;
		/** Trigger element snippet (defaults to Plus icon button) */
		children?: Snippet;
	}

	let {
		mode,
		composeId,
		mount = null,
		open = $bindable(false),
		onsuccess,
		children,
	}: VolumeFormProps = $props();

	// ── Constants ────────────────────────────────────────────────────────
	// Compose only supports "file" mount type; default mount path is "/"

	const SERVICE_TYPE = "compose" as const;
	const DEFAULT_MOUNT_TYPE: MountType = "file";
	const DEFAULT_MOUNT_PATH = "/";

	// ── State ────────────────────────────────────────────────────────────

	let mountType = $state<MountType>(DEFAULT_MOUNT_TYPE);
	let filePath = $state("");
	let content = $state("");
	let isPending = $state(false);
	let errorMsg = $state<string | null>(null);

	// Validation errors
	let filePathError = $state<string | null>(null);

	// ── Effects ──────────────────────────────────────────────────────────

	// Populate form when dialog opens for edit
	$effect(() => {
		if (open && mode === "edit" && mount) {
			mountType = mount.mount_type;
			filePath = mount.file_path ?? "";
			content = mount.content ?? "";
			clearErrors();
		}
	});

	// Reset form when dialog closes
	$effect(() => {
		if (!open && mode === "add") {
			resetForm();
		}
	});

	// ── Helpers ──────────────────────────────────────────────────────────

	function resetForm() {
		mountType = DEFAULT_MOUNT_TYPE;
		filePath = "";
		content = "";
		clearErrors();
	}

	function clearErrors() {
		filePathError = null;
		errorMsg = null;
	}

	function validate(): boolean {
		clearErrors();
		let valid = true;

		if (!filePath.trim()) {
			filePathError = "File path required";
			valid = false;
		}

		return valid;
	}

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (!validate()) return;

		isPending = true;
		errorMsg = null;

		try {
			if (mode === "add") {
				const body: CreateMountBody = {
					service_id: composeId,
					service_type: SERVICE_TYPE,
					mount_type: mountType,
					mount_path: DEFAULT_MOUNT_PATH,
					file_path: filePath.trim(),
					content: content,
				};
				await mountsApi.create(body);
				toast.success("Mount Created");
			} else {
				const body: UpdateMountBody = {
					mount_type: mountType,
					file_path: filePath.trim(),
					content: content,
				};
				await mountsApi.update(mount!.id, body);
				toast.success("Mount Updated");
			}

			open = false;
			if (mode === "add") resetForm();
			onsuccess?.();
		} catch {
			toast.error(
				mode === "add"
					? "Error creating the File mount"
					: "Error updating the File mount",
			);
			errorMsg =
				"Failed to " +
				(mode === "add" ? "create" : "update") +
				" mount.";
		} finally {
			isPending = false;
		}
	}

	// ── Derived ──────────────────────────────────────────────────────────

	let dialogTitle = $derived(
		mode === "add" ? "Volumes / Mounts" : "Update",
	);
	let dialogDescription = $derived(
		mode === "add" ? "" : "Update the mount",
	);
	let submitLabel = $derived(mode === "add" ? "Create" : "Update");
</script>

<!--
  Visual parity: matches Dokploy's AddVolumes/UpdateVolume with
  serviceType="compose" exactly.
  Dialog with sm:max-w-3xl.
  RadioGroup with only File Mount card, full-width col-span-3.
  Form fields with same labels and placeholders.
  CodeEditor for file content type.
  AlertBlock for file update warning in edit mode.
-->
<Dialog bind:open>
	{#if mode === "add"}
		<DialogTrigger>
			{#if children}
				{@render children()}
			{:else}
				<Button>
					<PlusIcon class="size-4" />
				</Button>
			{/if}
		</DialogTrigger>
	{/if}
	<DialogContent class="sm:max-w-3xl">
		<DialogHeader>
			<DialogTitle>{dialogTitle}</DialogTitle>
			{#if dialogDescription}
				<DialogDescription>{dialogDescription}</DialogDescription>
			{/if}
		</DialogHeader>

		{#if errorMsg}
			<AlertBlock type="error">{errorMsg}</AlertBlock>
		{/if}

		{#if mountType === "file" && mode === "edit"}
			<AlertBlock type="warning">
				Updating the mount will recreate the file or directory.
			</AlertBlock>
		{/if}

		<form
			id="compose-volume-form"
			onsubmit={handleSubmit}
			class="grid w-full gap-8"
		>
			<!-- Mount Type selection (only in add mode) -->
			{#if mode === "add"}
				<div class="space-y-3">
					<Label class="text-muted-foreground">Select the Mount Type</Label>
					<div class="grid w-full grid-cols-1 sm:grid-cols-2 md:grid-cols-3 gap-4">
						<!-- File Mount (only option for compose, full-width) -->
						<div class={cn("flex items-center space-x-3", "col-span-3")}>
							<div class="w-full">
								<RadioGroupItem value="file" id="file" class="peer sr-only" />
								<Label
									for="file"
									class="flex flex-col items-center justify-between rounded-md border-2 border-muted bg-popover p-4 hover:bg-accent hover:text-accent-foreground peer-data-[state=checked]:border-primary [&:has([data-state=checked])]:border-primary cursor-pointer"
								>
									File Mount
								</Label>
							</div>
						</div>
					</div>
				</div>
			{/if}

			<!-- Form fields -->
			<div class="flex flex-col gap-4">
				<Label class="text-lg font-semibold leading-none tracking-tight">
					Fill the next fields.
				</Label>
				<div class="flex flex-col gap-2">
					<!-- File mount: Content + File Path -->
					<div class="space-y-2 max-w-full max-w-[45rem]">
						<Label for="file-content">Content</Label>
						<CodeEditor
							bind:value={content}
							language="properties"
							placeholder={"NODE_ENV=production\nPORT=3000\n"}
							class="h-96 font-mono"
						/>
					</div>
					<div class="space-y-2">
						<Label for="file-path">File Path</Label>
						<Input
							id="file-path"
							placeholder="Name of the file"
							bind:value={filePath}
							disabled={mode === "edit"}
							aria-invalid={!!filePathError || undefined}
						/>
						{#if filePathError}
							<p class="text-sm font-medium text-destructive">{filePathError}</p>
						{/if}
					</div>
				</div>
			</div>

			<DialogFooter>
				<Button
					type="submit"
					form="compose-volume-form"
					disabled={isPending}
				>
					{#if isPending}
						<Spinner size="sm" />
					{/if}
					{submitLabel}
				</Button>
			</DialogFooter>
		</form>
	</DialogContent>
</Dialog>
