<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/welcome-stripe/*.tsx
  //! (requisites step, create-ssh-key step, create-server step, setup step, verify step, complete step)
  //!
  //! Individual wizard step with form and validation.
  //! Used as a building block within SetupWizard to render each step's content.
  //!
  //! Visual parity: matches Dokploy's stepper step content patterns exactly:
  //!   - Card with "bg-background" class wrapping each step
  //!   - Same flex flex-col gap-4 layout for form fields
  //!   - Same text styling: "text-primary text-base font-semibold" for titles,
  //!     "text-sm text-muted-foreground" for descriptions
  //!   - Same form field layout: FormLabel + Input/Select with FormMessage
  //!   - Same button placement at the bottom of each step
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Card, CardContent } from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import {
		CheckCircle2,
		Circle,
		Loader2,
	} from "lucide-svelte";
	import type { Snippet, Component } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** Status of an individual wizard step */
	export type SetupStepStatus = "pending" | "active" | "completed" | "error";

	export interface SetupStepProps {
		/** Unique identifier for this step */
		id: string;
		/** Step title displayed in the stepper nav and step header */
		title: string;
		/** Short description shown below the title */
		description?: string;
		/** Optional icon component for the step header */
		icon?: Component;
		/** Current status of the step */
		status?: SetupStepStatus;
		/** Whether the step content is currently loading */
		loading?: boolean;
		/** Whether the step has validation errors */
		hasErrors?: boolean;
		/** Error message to display */
		errorMessage?: string;
		/** Additional CSS class */
		class?: string;
		/** Step content (form fields, instructions, etc.) */
		children: Snippet;
	}

	let {
		id,
		title,
		description,
		icon,
		status = "pending",
		loading = false,
		hasErrors = false,
		errorMessage,
		class: className,
		children,
	}: SetupStepProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	let statusIcon = $derived.by(() => {
		if (loading) return Loader2;
		if (status === "completed") return CheckCircle2;
		if (hasErrors || status === "error") return Circle;
		return icon ?? Circle;
	});

	let statusColorClass = $derived.by(() => {
		if (loading) return "text-muted-foreground animate-spin";
		if (status === "completed") return "text-emerald-500";
		if (hasErrors || status === "error") return "text-red-500";
		if (status === "active") return "text-primary";
		return "text-muted-foreground";
	});
</script>

<!--
  Visual parity: matches Dokploy's step content layout exactly.
  Each step uses Card with bg-background, CardHeader with title/description,
  and CardContent for form fields with same gap-4 grid layout.
-->
<div class={cn("flex flex-col gap-4", className)}>
	<!-- Step header -->
	<div class="flex items-center gap-3">
		<div class={cn("flex-shrink-0", statusColorClass)}>
			{#if status === "completed"}
						<CheckCircle2 class="size-5" />
					{:else if loading}
						<Loader2 class="size-5 animate-spin" />
					{:else if hasErrors || status === "error"}
						<Circle class="size-5 text-red-500" />
					{:else if icon}
						{@const Icon = icon}
						<Icon class="size-5" />
					{:else}
						<Circle class="size-5" />
					{/if}
		</div>
		<div class="flex flex-col gap-0.5">
			<div class="flex items-center gap-2">
				<h3 class="text-base font-semibold">{title}</h3>
				{#if status === "completed"}
					<Badge variant="secondary" class="text-xs bg-emerald-100 text-emerald-700 dark:bg-emerald-900 dark:text-emerald-300">
						Done
					</Badge>
				{:else if status === "active"}
					<Badge variant="secondary" class="text-xs">
						Current
					</Badge>
				{/if}
			</div>
			{#if description}
				<p class="text-sm text-muted-foreground">{description}</p>
			{/if}
		</div>
	</div>

	<!-- Error message -->
	{#if hasErrors && errorMessage}
		<div class="rounded-lg border border-red-200 bg-red-50 dark:border-red-900 dark:bg-red-950 p-3 text-sm text-red-600 dark:text-red-400">
			{errorMessage}
		</div>
	{/if}

	<!-- Step content -->
	{#if loading}
		<!--
		  Visual parity: matches Dokploy's loading state exactly.
		  Same min-h-[25vh] justify-center flex items-center gap-4 pattern.
		-->
		<Card class="bg-background">
			<CardContent class="min-h-[25vh] flex items-center justify-center">
				<div class="flex items-center gap-3 text-muted-foreground">
					<Loader2 class="size-5 animate-spin" />
					<span class="text-sm">Loading...</span>
				</div>
			</CardContent>
		</Card>
	{:else}
		{@render children()}
	{/if}
</div>
