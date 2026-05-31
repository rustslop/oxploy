<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (welcome section)
  //! And: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (no-projects empty state)
  //!
  //! Welcome panel displayed on the dashboard when the user has no projects yet.
  //! Visual parity: uses the same layout patterns as Dokploy's empty project states
  //! with quick action buttons to guide first-time users.
-->
<script lang="ts">
	import { push } from "svelte-spa-router";
	import { ArrowRight, FolderPlus, Rocket, Settings, BookOpen } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";

	export interface WelcomePanelProps {
		/** User's first name for personalized greeting */
		firstName?: string;
		/** Additional CSS class */
		class?: string;
	}

	let {
		firstName,
		class: className,
	}: WelcomePanelProps = $props();

	let greeting = $derived(
		firstName ? `Welcome, ${firstName}!` : "Welcome to Oxploy!"
	);
</script>

<!--
  Visual parity: matches Dokploy's dashboard welcome section and
  projects empty state patterns:
    - Same outer Card with bg-sidebar, p-2.5, rounded-xl, min-h-[85vh]
    - Same inner rounded-xl bg-background shadow-md p-6
    - Same h1 text-3xl font-semibold tracking-tight
    - Same centered empty state pattern with size-8 icon and muted text
-->
<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-8 h-full">
			<!-- Welcome header -->
			<div class="flex flex-col gap-6 sm:flex-row sm:items-end sm:justify-between">
				<h1 class="text-3xl font-semibold tracking-tight">
					{greeting}
				</h1>
			</div>

			<!-- Hero section -->
			<div class="flex flex-col items-center justify-center gap-6 py-16">
				<div class="rounded-full bg-muted p-4">
					<Rocket class="size-10 text-muted-foreground" />
				</div>
				<div class="flex flex-col items-center gap-2 text-center max-w-md">
					<h2 class="text-xl font-semibold">Get started with Oxploy</h2>
					<p class="text-sm text-muted-foreground">
						Deploy your applications, databases, and services with ease.
						Create your first project to get started.
					</p>
				</div>

				<!-- Quick actions grid -->
				<div class="grid grid-cols-1 sm:grid-cols-3 gap-3 w-full max-w-lg mt-4">
					<Button
						variant="outline"
						class="flex flex-col items-center gap-2 h-auto py-4"
						onclick={() => push("/dashboard/projects")}
					>
						<FolderPlus class="size-5" />
						<span class="text-xs font-medium">Create Project</span>
					</Button>

					<Button
						variant="outline"
						class="flex flex-col items-center gap-2 h-auto py-4"
						onclick={() => push("/dashboard/settings/server")}
					>
						<Settings class="size-5" />
						<span class="text-xs font-medium">Setup Server</span>
					</Button>

					<Button
						variant="outline"
						class="flex flex-col items-center gap-2 h-auto py-4"
						onclick={() => { window.open("https://docs.oxploy.com", "_blank"); }}
					>
						<BookOpen class="size-5" />
						<span class="text-xs font-medium">Read Docs</span>
					</Button>
				</div>
			</div>

			<!-- CTA button -->
			<div class="flex justify-center">
				<Button
					variant="secondary"
					class="w-fit"
					onclick={() => push("/dashboard/projects")}
				>
					Go to projects
					<ArrowRight class="size-4" />
				</Button>
			</div>
		</div>
	</Card>
</div>
