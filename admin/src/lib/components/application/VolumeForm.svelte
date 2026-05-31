<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/volumes/add-volumes.tsx
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/volumes/update-volume.tsx

  Dialog form for adding or editing a volume/mount entry.
  Visual parity: matches Dokploy's AddVolumes and UpdateVolume exactly —
  same Dialog with sm:max-w-3xl, same RadioGroup for mount type selection
  (bind/volume/file cards with border-2), same form fields layout, same
  AlertBlock warnings, same CodeEditor for file content, same footer button.

  Props:
    mode        — "add" or "edit"
    serviceId   — the parent service ID
    serviceType — the parent service type (controls field visibility)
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
		type MountServiceType,
		type CreateMountBody,
		type UpdateMountBody,
	} from "$lib/api/client";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface VolumeFormProps {
		/** "add" to create a new mount, "edit" to update an existing one */
		mode: "add" | "edit";
		/** Parent service ID */
		serviceId: string;
		/** Parent service type — controls which fields/modes are shown */
		serviceType: MountServiceType;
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
		serviceId,
		serviceType,
		mount = null,
		open = $bindable(false),
		onsuccess,
		children,
	}: VolumeFormProps = $props();

	// ── Derived defaults ──────────────────────────────────────────────────

	let defaultMountType: MountType = $derived(serviceType === "compose" ? "file" : "bind");
	let defaultMountPath: string = $derived(serviceType === "compose" ? "/" : "");

	// ── State ────────────────────────────────────────────────────────────

	let mountType = $state<MountType>(defaultMountType);
	let hostPath = $state("");
	let volumeName = $state("");
	let mountPath = $state(defaultMountPath);
	let filePath = $state("");
	let content = $state("");
	let isPending = $state(false);
	let errorMsg = $state<string | null>(null);

	// Validation errors
	let hostPathError = $state<string | null>(null);
	let volumeNameError = $state<string | null>(null);
	let mountPathError = $state<string | null>(null);
	let filePathError = $state<string | null>(null);

	// ── Effects ──────────────────────────────────────────────────────────

	// Populate form when dialog opens for edit
	$effect(() => {
		if (open && mode === "edit" && mount) {
			mountType = mount.mount_type;
			hostPath = mount.host_path ?? "";
			volumeName = mount.volume_name ?? "";
			mountPath = mount.mount_path;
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
		mountType = defaultMountType;
		hostPath = "";
		volumeName = "";
		mountPath = defaultMountPath;
		filePath = "";
		content = "";
		clearErrors();
	}

	function clearErrors() {
		hostPathError = null;
		volumeNameError = null;
		mountPathError = null;
		filePathError = null;
		errorMsg = null;
	}

	function validate(): boolean {
		clearErrors();
		let valid = true;

		if (mountType === "bind" && !hostPath.trim()) {
			hostPathError = "Host path required";
			valid = false;
		}

		if (mountType === "volume") {
			if (!volumeName.trim()) {
				volumeNameError = "Volume name required";
				valid = false;
			} else if (!/^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/.test(volumeName.trim())) {
				volumeNameError = "Invalid volume name. Use letters, numbers, '._-' and start with a letter/number.";
				valid = false;
			}
		}

		if (mountType === "file" && !filePath.trim()) {
			filePathError = "File path required";
			valid = false;
		}

		if (serviceType !== "compose" && !mountPath.trim()) {
			mountPathError = "Mount path required";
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
					service_id: serviceId,
					service_type: serviceType,
					mount_type: mountType,
					mount_path: mountPath.trim(),
				};
				if (mountType === "bind") body.host_path = hostPath.trim();
				if (mountType === "volume") body.volume_name = volumeName.trim();
				if (mountType === "file") {
					body.file_path = filePath.trim();
					body.content = content;
				}
				await mountsApi.create(body);
				toast.success("Mount Created");
			} else {
				const body: UpdateMountBody = {
					mount_type: mountType,
				};
				if (serviceType !== "compose") body.mount_path = mountPath.trim();
				if (mountType === "bind") body.host_path = hostPath.trim();
				if (mountType === "volume") body.volume_name = volumeName.trim();
				if (mountType === "file") {
					body.file_path = filePath.trim();
					body.content = content;
				}
				await mountsApi.update(mount!.id, body);
				toast.success("Mount Updated");
			}

			open = false;
			if (mode === "add") resetForm();
			onsuccess?.();
		} catch {
			const typeLabel = mountType === "bind" ? "Bind mount" : mountType === "volume" ? "Volume mount" : "File mount";
			const action = mode === "add" ? "creating" : "updating";
			toast.error("Error " + action + " the " + typeLabel);
			errorMsg = "Failed to " + (mode === "add" ? "create" : "update") + " mount.";
		} finally {
			isPending = false;
		}
	}

	// ── Derived ──────────────────────────────────────────────────────────

	let dialogTitle = $derived(mode === "add" ? "Volumes / Mounts" : "Update");
	let dialogDescription = $derived(mode === "add" ? "" : "Update the mount");
	let submitLabel = $derived(mode === "add" ? "Create" : "Update");
</script>

<!--
  Visual parity: matches Dokploy's AddVolumes/UpdateVolume exactly.
  Dialog with sm:max-w-3xl.
  RadioGroup grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 for type selection
  with RadioGroupItem + Label cards with border-2.
  Form fields with same labels and placeholders.
  CodeEditor for file content type.
  AlertBlock for bind mount cluster warning.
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
			id="volume-form"
			onsubmit={handleSubmit}
			class="grid w-full gap-8"
		>
			<!-- Mount Type selection (only in add mode, or shown as info in edit) -->
			{#if mode === "add"}
				<div class="space-y-3">
					<Label class="text-muted-foreground">Select the Mount Type</Label>
					<div class="grid w-full grid-cols-1 sm:grid-cols-2 md:grid-cols-3 gap-4">
						{#if serviceType !== "compose"}
							<!-- Bind Mount -->
							<div class="flex items-center space-x-3">
								<div class="w-full">
									<RadioGroupItem value="bind" id="bind" class="peer sr-only" />
									<Label
										for="bind"
										class="flex flex-col items-center justify-between rounded-md border-2 border-muted bg-popover p-4 hover:bg-accent hover:text-accent-foreground peer-data-[state=checked]:border-primary [&:has([data-state=checked])]:border-primary cursor-pointer"
									>
										Bind Mount
									</Label>
								</div>
							</div>

							<!-- Volume Mount -->
							<div class="flex items-center space-x-3">
								<div class="w-full">
									<RadioGroupItem value="volume" id="volume" class="peer sr-only" />
									<Label
										for="volume"
										class="flex flex-col items-center justify-between rounded-md border-2 border-muted bg-popover p-4 hover:bg-accent hover:text-accent-foreground peer-data-[state=checked]:border-primary [&:has([data-state=checked])]:border-primary cursor-pointer"
									>
										Volume Mount
									</Label>
								</div>
							</div>
						{/if}

						<!-- File Mount -->
						<div class={cn("flex items-center space-x-3", serviceType === "compose" && "col-span-3")}>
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

			<!-- Bind mount cluster warning -->
			{#if mountType === "bind"}
				<AlertBlock>
					<div class="space-y-2">
						<p>
							Make sure the host path is a valid path and exists in the host machine.
						</p>
						<p class="text-sm text-muted-foreground">
							<strong>Cluster Warning:</strong> If you're using cluster
							features, bind mounts may cause deployment failures since
							the path must exist on all worker/manager nodes. Consider
							using external tools to distribute the folder across nodes
							or use named volumes instead.
						</p>
					</div>
				</AlertBlock>
			{/if}

			<!-- Form fields -->
			<div class="flex flex-col gap-4">
				<Label class="text-lg font-semibold leading-none tracking-tight">
					Fill the next fields.
				</Label>
				<div class="flex flex-col gap-2">
					<!-- Host Path (bind type) -->
					{#if mountType === "bind"}
						<div class="space-y-2">
							<Label for="host-path">Host Path</Label>
							<Input
								id="host-path"
								placeholder="Host Path"
								bind:value={hostPath}
								aria-invalid={!!hostPathError || undefined}
							/>
							{#if hostPathError}
								<p class="text-sm font-medium text-destructive">{hostPathError}</p>
							{/if}
						</div>
					{/if}

					<!-- Volume Name (volume type) -->
					{#if mountType === "volume"}
						<div class="space-y-2">
							<Label for="volume-name">Volume Name</Label>
							<Input
								id="volume-name"
								placeholder="Volume Name"
								bind:value={volumeName}
								aria-invalid={!!volumeNameError || undefined}
							/>
							{#if volumeNameError}
								<p class="text-sm font-medium text-destructive">{volumeNameError}</p>
							{/if}
						</div>
					{/if}

					<!-- File mount: Content + File Path -->
					{#if mountType === "file"}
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
					{/if}

					<!-- Mount Path (hidden for compose) -->
					{#if serviceType !== "compose"}
						<div class="space-y-2">
							<Label for="mount-path">Mount Path (In the container)</Label>
							<Input
								id="mount-path"
								placeholder="Mount Path"
								bind:value={mountPath}
								aria-invalid={!!mountPathError || undefined}
							/>
							{#if mountPathError}
								<p class="text-sm font-medium text-destructive">{mountPathError}</p>
							{/if}
						</div>
					{/if}
				</div>
			</div>

			<DialogFooter>
				<Button
					type="submit"
					form="volume-form"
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
