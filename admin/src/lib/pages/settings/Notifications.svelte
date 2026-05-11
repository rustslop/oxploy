<script lang="ts">
	import { createQuery } from "@tanstack/svelte-query";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Plus, Bell, MessageSquare, Send, Megaphone } from "lucide-svelte";
	import { notificationsApi, type Notification } from "$lib/api/client";

	const notifications = createQuery(() => ({
		queryKey: ["notifications"],
		queryFn: () => notificationsApi.list(),
	}));

	const typeIcon: Record<string, typeof Bell> = {
		slack: MessageSquare,
		telegram: Send,
		discord: Megaphone,
		email: Bell,
	};

	const typeBadge: Record<string, string> = {
		slack: "bg-purple-100 text-purple-700",
		telegram: "bg-blue-100 text-blue-700",
		discord: "bg-indigo-100 text-indigo-700",
		email: "bg-amber-100 text-amber-700",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Notifications</h1>
				<Button>
					<Plus class="size-4" />
					Add Channel
				</Button>
			</div>

			{#if notifications.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-20 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !notifications.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Bell class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No notification channels</p>
						<p class="text-xs text-muted-foreground mt-1">Add a Slack, Discord, Telegram, or email channel for alerts.</p>
					</div>
				</div>
			{:else}
				<div class="flex flex-col gap-3">
					{#each notifications.data as notif (notif.notificationId)}
						<div class="rounded-xl border bg-transparent hover:bg-border/50 transition-colors p-5 flex items-center justify-between">
							<div class="flex items-center gap-4">
								<div class="size-10 rounded-lg bg-muted flex items-center justify-center">
									<svelte:component this={typeIcon[notif.notificationType] ?? Bell} class="size-5 text-muted-foreground" />
								</div>
								<div class="flex flex-col">
									<span class="text-sm font-medium">{notif.name}</span>
									<span class="text-xs px-1.5 py-0.5 rounded-full w-fit mt-1 {typeBadge[notif.notificationType] ?? 'bg-muted text-muted-foreground'}">
										{notif.notificationType}
									</span>
								</div>
							</div>
							<div class="flex items-center gap-3 text-xs text-muted-foreground">
								{#if notif.appDeploy}
									<span class="px-2 py-0.5 rounded bg-emerald-50 text-emerald-700">Deploy</span>
								{/if}
								{#if notif.appBuildError}
									<span class="px-2 py-0.5 rounded bg-red-50 text-red-700">Build Error</span>
								{/if}
								{#if notif.databaseBackup}
									<span class="px-2 py-0.5 rounded bg-blue-50 text-blue-700">DB Backup</span>
								{/if}
							</div>
						</div>
					{/each}
				</div>
			{/if}
		</div>
	</Card>
</div>
