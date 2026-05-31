<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/redirects/handle-redirect.tsx

  Dialog form for creating or editing a redirect rule.
  Visual parity: matches Dokploy's HandleRedirect component exactly —
  same Dialog structure, same preset selector, same form fields (regex,
  replacement, permanent switch), same Tailwind classes.

  Props:
    applicationId — the application this redirect belongs to
    redirectId   — optional; when present the form edits an existing redirect
    open         — bindable open state for the dialog
    children     — snippet rendered as the dialog trigger

  Events:
    onsaved — called after a successful create/update
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import PencilLine from "@lucide/svelte/icons/pencil-line";
	import Plus from "@lucide/svelte/icons/plus";
	import type { Snippet } from "svelte";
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
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import { Separator } from "$lib/components/ui/separator";
	import { Switch } from "$lib/components/ui/switch";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { redirectsApi, type Redirect, type CreateRedirectBody, type UpdateRedirectBody } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface RedirectFormProps {
		/** Application ID */
		applicationId: string;
		/** Optional redirect ID; when present the form edits an existing redirect */
		redirectId?: string;
		/** Bindable open state */
		open?: boolean;
		/** Callback after successful create/update */
		onsaved?: () => void;
		/** Trigger element */
		children?: Snippet;
	}

	let {
		applicationId,
		redirectId,
		open = $bindable(false),
		onsaved,
		children,
	}: RedirectFormProps = $props();

	// ── Redirect presets (matches Dokploy exactly) ───────────────────────

	interface RedirectPreset {
		id: string;
		label: string;
		redirect: { regex: string; permanent: boolean; replacement: string };
	}

	const redirectPresets: RedirectPreset[] = [
		{
			id: "to-www",
			label: "Redirect to www",
			redirect: {
				regex: "^https?://(?:www.)?(.+)",
				permanent: true,
				replacement: "https://www.${1}",
			},
		},
		{
			id: "to-non-www",
			label: "Redirect to non-www",
			redirect: {
				regex: "^https?://www.(.+)",
				permanent: true,
				replacement: "https://${1}",
			},
		},
	];

	// ── State ────────────────────────────────────────────────────────────

	let regex = $state("");
	let replacement = $state("");
	let permanent = $state(false);
	let presetSelected = $state("");

	// ── Queries ──────────────────────────────────────────────────────────

	const existingRedirect = useQuery<Redirect>(
		() => redirectsApi.get(redirectId ?? ""),
		0,
	);

	// ── Mutations ────────────────────────────────────────────────────────

	const createMutation = useMutation<CreateRedirectBody, Redirect>(
		(vars) => redirectsApi.create(vars),
	);

	const updateMutation = useMutation<{ id: string; body: UpdateRedirectBody }, Redirect>(
		(vars) => redirectsApi.update(vars.id, vars.body),
	);

	let isPending = $derived(redirectId ? updateMutation.isPending : createMutation.isPending);
	let isError = $derived(redirectId ? updateMutation.isError : createMutation.isError);
	let error = $derived(redirectId ? updateMutation.error : createMutation.error);

	// ── Effects ──────────────────────────────────────────────────────────

	// Populate form when editing an existing redirect
	$effect(() => {
		if (redirectId && existingRedirect.data) {
			regex = existingRedirect.data.regex;
			replacement = existingRedirect.data.replacement;
			permanent = existingRedirect.data.permanent;
		}
	});

	// Reset form when dialog opens for create mode
	$effect(() => {
		if (open && !redirectId) {
			regex = "";
			replacement = "";
			permanent = false;
			presetSelected = "";
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function handlePresetSelect(presetId: string) {
		const preset = redirectPresets.find((p) => p.id === presetId);
		if (!preset) return;
		regex = preset.redirect.regex;
		permanent = preset.redirect.permanent;
		replacement = preset.redirect.replacement;
		presetSelected = presetId;
	}

	async function handleSubmit() {
		if (!regex.trim()) {
			toast.error("Regex is required");
			return;
		}
		if (!replacement.trim()) {
			toast.error("Replacement is required");
			return;
		}

		try {
			if (redirectId) {
				await updateMutation.mutate({
					id: redirectId,
					body: { regex, replacement, permanent },
				});
				toast.success("Redirect Updated");
			} else {
				await createMutation.mutate({
					application_id: applicationId,
					regex,
					replacement,
					permanent,
				});
				toast.success("Redirect Created");
			}
			open = false;
			onsaved?.();
		} catch {
			toast.error(
				redirectId
					? "Error updating the redirect"
					: "Error creating the redirect",
			);
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's HandleRedirect component exactly.
  Same Dialog structure with sm:max-w-lg, same form layout with
  preset Select, Separator, form fields, permanent switch, and footer.
-->
<Dialog bind:open>
	<DialogTrigger>
		{#if children}
			{@render children()}
		{:else if redirectId}
			<Button
				variant="ghost"
				size="icon"
				class="group hover:bg-blue-500/10"
			>
				<PencilLine class="size-3.5 text-primary group-hover:text-blue-500" />
			</Button>
		{:else}
			<Button>
				<Plus class="size-4" />
				Add Redirect
			</Button>
		{/if}
	</DialogTrigger>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Redirects</DialogTitle>
			<DialogDescription>
				Redirects are used to redirect requests to another url.
			</DialogDescription>
		</DialogHeader>

		{#if isError && error}
			<AlertBlock type="error">{error}</AlertBlock>
		{/if}

		<!-- Presets selector — matches Dokploy layout exactly -->
		<div class="md:col-span-2">
			<Label>Presets</Label>
			<Select
				onValueChange={handlePresetSelect}
				value={presetSelected}
			>
				<SelectTrigger>
					<SelectValue placeholder="No preset selected" />
				</SelectTrigger>
				<SelectContent>
					{#each redirectPresets as preset}
						<SelectItem value={preset.id}>
							{preset.label}
						</SelectItem>
					{/each}
				</SelectContent>
			</Select>
		</div>

		<Separator />

		<!-- Form fields — matches Dokploy form layout exactly -->
		<form
			id="redirect-form"
			onsubmit={(e) => { e.preventDefault(); handleSubmit(); }}
			class="grid w-full gap-4"
		>
			<div class="flex flex-col gap-4">
				<div class="flex flex-col gap-2">
					<Label for="redirect-regex">Regex</Label>
					<Input
						id="redirect-regex"
						placeholder="^http://localhost/(.*)"
						bind:value={regex}
					/>
				</div>

				<div class="flex flex-col gap-2">
					<Label for="redirect-replacement">Replacement</Label>
					<Input
						id="redirect-replacement"
						placeholder="http://mydomain/$${1}"
						bind:value={replacement}
					/>
				</div>

				<!--
				  Visual parity: matches Dokploy's permanent switch exactly —
				  same "flex flex-row items-center justify-between p-3 mt-4 border
				  rounded-lg shadow-sm" container, same label + description.
				-->
				<div class="flex flex-row items-center justify-between p-3 mt-4 border rounded-lg shadow-sm">
					<div class="space-y-0.5">
						<Label>Permanent</Label>
						<p class="text-sm text-muted-foreground">
							Set the permanent option to true to apply a permanent redirection.
						</p>
					</div>
					<Switch
						checked={permanent}
						onCheckedChange={(checked: boolean) => { permanent = checked; }}
					/>
				</div>
			</div>
		</form>

		<DialogFooter>
			<Button
				form="redirect-form"
				type="submit"
				disabled={isPending}
			>
				{redirectId ? "Update" : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
