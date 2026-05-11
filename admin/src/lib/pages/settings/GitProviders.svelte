<script lang="ts">
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { GitBranch, Globe, Code2, Plus } from "lucide-svelte";

	const providers = [
		{ id: "github", name: "GitHub", icon: GitBranch, connected: false },
		{ id: "gitlab", name: "GitLab", icon: Globe, connected: false },
		{ id: "gitea", name: "Gitea", icon: Code2, connected: false },
		{ id: "bitbucket", name: "Bitbucket", icon: GitBranch, connected: false },
	];
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<h1 class="text-2xl font-semibold tracking-tight">Git Providers</h1>

			<div class="grid grid-cols-1 sm:grid-cols-2 gap-4 max-w-3xl">
				{#each providers as provider (provider.id)}
					<div class="rounded-xl border bg-transparent hover:bg-border/50 transition-colors p-5 flex items-center justify-between">
						<div class="flex items-center gap-3">
							<svelte:component this={provider.icon} class="size-5 text-muted-foreground" />
							<div>
								<span class="text-sm font-medium">{provider.name}</span>
								{#if provider.connected}
									<span class="text-xs text-emerald-600 ml-2">Connected</span>
								{/if}
							</div>
						</div>
						<Button variant="outline" size="sm">
							{provider.connected ? "Configure" : "Connect"}
						</Button>
					</div>
				{/each}
			</div>
		</div>
	</Card>
</div>
