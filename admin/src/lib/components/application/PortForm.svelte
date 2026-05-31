<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/ports/handle-ports.tsx

  Dialog form for creating or editing a port mapping.
  Visual parity: matches Dokploy's HandlePorts component exactly — same Dialog
  layout with trigger button (icon for edit, label for create), same form fields
  (Published Port input, Publish Mode select, Target Port input, Protocol select),
  same Host Mode warning AlertBlock, same Tailwind classes.

  Props:
    applicationId — the application ID
    portId        — optional; when provided the form is in edit mode
    children      — optional trigger content (defaults to Plus icon for create mode)
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Plus from "@lucide/svelte/icons/plus";
	import PencilLine from "@lucide/svelte/icons/pencil-line";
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
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import {
		portsApi,
		type Port,
		type PortPublishMode,
		type PortProtocol,
	} from "$lib/api/client";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface PortFormProps {
		/** Application ID */
		applicationId: string;
		/** Port ID — when provided, form is in edit mode */
		portId?: string;
		/** Trigger content — defaults to Plus icon (create) or Pencil icon (edit) */
		children?: Snippet;
	}

	let {
		applicationId,
		portId,
		children,
	}: PortFormProps = $props();

	let isEditMode = $derived(!!portId);

	// ── State ────────────────────────────────────────────────────────────

	let isOpen = $state(false);
	let publishedPort = $state(0);
	let publishMode = $state<PortPublishMode>("ingress");
	let targetPort = $state(0);
	let protocol = $state<PortProtocol>("tcp");
	let publishedPortError = $state<string | null>(null);
	let targetPortError = $state<string | null>(null);

	// ── Mutations ────────────────────────────────────────────────────────

	const createMutation = useMutation(portsApi.create);

	const updateMutation = useMutation(portsApi.update);

	let activeMutation = $derived(isEditMode ? updateMutation : createMutation);

	// ── Effects ──────────────────────────────────────────────────────────

	// Load port data when editing
	$effect(() => {
		if (isOpen && portId) {
			portsApi.one(portId).then((port: Port) => {
				publishedPort = port.published_port;
				publishMode = port.publish_mode;
				targetPort = port.target_port;
				protocol = port.protocol;
				publishedPortError = null;
				targetPortError = null;
			}).catch(() => {
				toast.error("Error loading port data");
			});
		} else if (isOpen && !portId) {
			// Reset form for create mode
			publishedPort = 0;
			publishMode = "ingress";
			targetPort = 0;
			protocol = "tcp";
			publishedPortError = null;
			targetPortError = null;
		}
	});

	// ── Validation ───────────────────────────────────────────────────────

	function validatePort(value: number, fieldName: string): string | null {
		if (!Number.isInteger(value) || value < 1 || value > 65535) {
			return `${fieldName} must be between 1 and 65535`;
		}
		return null;
	}

	function validate(): boolean {
		publishedPortError = validatePort(publishedPort, "Published Port");
		targetPortError = validatePort(targetPort, "Target Port");
		return !publishedPortError && !targetPortError;
	}

	// ── Handlers ─────────────────────────────────────────────────────────

	function handlePublishedPortInput(e: Event) {
		const input = e.target as HTMLInputElement;
		const value = input.value;
		if (value === "") {
			publishedPort = 0;
		} else {
			const num = Number.parseInt(value, 10);
			if (!Number.isNaN(num)) {
				publishedPort = num;
			}
		}
	}

	function handleTargetPortInput(e: Event) {
		const input = e.target as HTMLInputElement;
		const value = input.value;
		if (value === "") {
			targetPort = 0;
		} else {
			const num = Number.parseInt(value, 10);
			if (!Number.isNaN(num)) {
				targetPort = num;
			}
		}
	}

	function handlePublishModeChange(v: string) {
		publishMode = v as PortPublishMode;
	}

	function handleProtocolChange(v: string) {
		protocol = v as PortProtocol;
	}

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (!validate()) return;

		try {
			if (isEditMode && portId) {
				await updateMutation.mutate({
					id: portId,
					published_port: publishedPort,
					publish_mode: publishMode,
					target_port: targetPort,
					protocol,
				});
				toast.success("Port Updated");
			} else {
				await createMutation.mutate({
					application_id: applicationId,
					published_port: publishedPort,
					publish_mode: publishMode,
					target_port: targetPort,
					protocol,
				});
				toast.success("Port Created");
			}
			isOpen = false;
		} catch {
			toast.error(isEditMode ? "Error updating the port" : "Error creating the port");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's HandlePorts component exactly.
  Dialog trigger: icon button (PencilLine) for edit mode, Button with children for create mode.
  Dialog content: "Ports" title, form fields in grid gap-4 layout,
  Host Mode warning AlertBlock, Create/Update submit button in footer.
-->
<Dialog bind:open={isOpen}>
	<DialogTrigger>
		{#if isEditMode}
			<Button
				variant="ghost"
				size="icon"
				class="group hover:bg-blue-500/10"
			>
				<PencilLine class="size-3.5 text-primary group-hover:text-blue-500" />
			</Button>
		{:else if children}
			<Button>
				{@render children()}
			</Button>
		{:else}
			<Button>
				<Plus class="h-4 w-4" />
			</Button>
		{/if}
	</DialogTrigger>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Ports</DialogTitle>
			<DialogDescription>
				Ports are used to expose your application to the internet.
			</DialogDescription>
		</DialogHeader>

		{#if activeMutation.isError}
			<AlertBlock type="error">{activeMutation.error}</AlertBlock>
		{/if}

		<form
			id="hook-form-add-port"
			onsubmit={handleSubmit}
			class="grid w-full gap-4"
		>
			<div class="flex flex-col gap-4">
				<!-- Published Port -->
				<div class="space-y-2">
					<Label for="published-port">Published Port</Label>
					<Input
						id="published-port"
						placeholder="1-65535"
						value={publishedPort?.toString() || ""}
						oninput={handlePublishedPortInput}
						aria-invalid={!!publishedPortError || undefined}
					/>
					{#if publishedPortError}
						<p class="text-sm font-medium text-destructive">{publishedPortError}</p>
					{/if}
				</div>

				<!-- Publish Mode -->
				<div class="space-y-2">
					<Label>Published Port Mode</Label>
					<!-- @ts-ignore — bits-ui Select union type inference requires type="single" to narrow value to string -->
					<Select
						type="single"
						value={publishMode}
						onValueChange={handlePublishModeChange}
					>
						<SelectTrigger placeholder="Select a publish mode for the port" />
						<SelectContent>
							<SelectItem value="ingress">Ingress</SelectItem>
							<SelectItem value="host">Host</SelectItem>
						</SelectContent>
					</Select>
				</div>

				<!-- Target Port -->
				<div class="space-y-2">
					<Label for="target-port">Target Port</Label>
					<Input
						id="target-port"
						placeholder="1-65535"
						value={targetPort?.toString() || ""}
						oninput={handleTargetPortInput}
						aria-invalid={!!targetPortError || undefined}
					/>
					{#if targetPortError}
						<p class="text-sm font-medium text-destructive">{targetPortError}</p>
					{/if}
				</div>

				<!-- Protocol -->
				<div class="space-y-2">
					<Label>Protocol</Label>
					<!-- @ts-ignore — bits-ui Select union type inference requires type="single" to narrow value to string -->
					<Select
						type="single"
						value={protocol}
						onValueChange={handleProtocolChange}
					>
						<SelectTrigger placeholder="Select a protocol" />
						<SelectContent>
							<SelectItem value="tcp">TCP</SelectItem>
							<SelectItem value="udp">UDP</SelectItem>
						</SelectContent>
					</Select>
				</div>
			</div>
		</form>

		{#if publishMode === "host"}
			<AlertBlock type="warning" class="mt-4">
				<strong>Host Mode Limitation:</strong> When using Host publish
				mode, Docker Swarm has limitations that prevent proper container
				updates during deployments. Old containers may not be replaced
				automatically. Consider using Ingress mode instead, or be prepared
				to manually stop/start the application after deployments.
			</AlertBlock>
		{/if}

		<DialogFooter>
			<Button
				type="submit"
				form="hook-form-add-port"
				disabled={activeMutation.isPending}
			>
				{#if activeMutation.isPending}
					<Spinner size="sm" />
				{/if}
				{isEditMode ? "Update" : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
