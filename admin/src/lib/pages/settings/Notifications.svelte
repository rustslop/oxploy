<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import { Plus, MoreVertical, Trash2, Bell, MessageSquare, Send, Megaphone, Webhook, Radio, Mail } from "lucide-svelte";
	import { notificationsApi, type Notification } from "$lib/api/client";

	let createOpen = $state(false);
	let deleteOpen = $state(false);
	let deletingNotif: Notification | null = $state(null);
	let isCreating = $state(false);
	let isDeleting = $state(false);
	let isTesting = $state(false);
	let testingNotif: Notification | null = $state(null);
	let testResult = $state<{ ok: boolean } | null>(null);

	let formName = $state("");
	let formType = $state("slack");
	let formWebhookUrl = $state("");
	let formTelegramChatId = $state("");
	let formTelegramBotToken = $state("");
	let formEmailAddress = $state("");
	let formGotifyUrl = $state("");
	let formGotifyToken = $state("");
	let formNtfyUrl = $state("");
	let formNtfyTopic = $state("");

	const notifications = useQuery(() => notificationsApi.list());

	const typeIcon: Record<string, typeof Bell> = {
		slack: MessageSquare,
		telegram: Send,
		discord: Megaphone,
		email: Mail,
		webhook: Webhook,
		gotify: Radio,
		ntfy: Bell,
	};

	const typeBadge: Record<string, string> = {
		slack: "bg-purple-100 text-purple-700",
		telegram: "bg-blue-100 text-blue-700",
		discord: "bg-indigo-100 text-indigo-700",
		email: "bg-amber-100 text-amber-700",
		webhook: "bg-gray-100 text-gray-700",
		gotify: "bg-emerald-100 text-emerald-700",
		ntfy: "bg-orange-100 text-orange-700",
	};

	function resetCreateForm() {
		formName = "";
		formType = "slack";
		formWebhookUrl = "";
		formTelegramChatId = "";
		formTelegramBotToken = "";
		formEmailAddress = "";
		formGotifyUrl = "";
		formGotifyToken = "";
		formNtfyUrl = "";
		formNtfyTopic = "";
	}

	function buildCreateBody() {
		const base = {
			name: formName.trim(),
			notification_type: formType,
			organization_id: "default",
		};
		switch (formType) {
			case "slack":
				return { ...base, slack_webhook_url: formWebhookUrl.trim() };
			case "discord":
				return { ...base, discord_webhook_url: formWebhookUrl.trim() };
			case "webhook":
				return { ...base, webhook_url: formWebhookUrl.trim() };
			case "telegram":
				return { ...base, telegram_chat_id: formTelegramChatId.trim(), telegram_bot_token: formTelegramBotToken.trim() };
			case "email":
				return { ...base, email_address: formEmailAddress.trim() };
			case "gotify":
				return { ...base, gotify_url: formGotifyUrl.trim(), gotify_token: formGotifyToken.trim() };
			case "ntfy":
				return { ...base, ntfy_url: formNtfyUrl.trim(), ntfy_topic: formNtfyTopic.trim() };
			default:
				return base;
		}
	}

	function isFormValid(): boolean {
		if (!formName.trim()) return false;
		switch (formType) {
			case "slack":
			case "discord":
			case "webhook":
				return !!formWebhookUrl.trim();
			case "telegram":
				return !!formTelegramChatId.trim() && !!formTelegramBotToken.trim();
			case "email":
				return !!formEmailAddress.trim();
			case "gotify":
				return !!formGotifyUrl.trim() && !!formGotifyToken.trim();
			case "ntfy":
				return !!formNtfyUrl.trim() && !!formNtfyTopic.trim();
			default:
				return false;
		}
	}

	async function handleCreate() {
		if (!isFormValid()) return;
		isCreating = true;
		try {
			await notificationsApi.create(buildCreateBody());
			createOpen = false;
			resetCreateForm();
			await notifications.refetch();
		} catch (e) {
			console.error("Failed to create notification channel:", e);
		} finally {
			isCreating = false;
		}
	}

	async function handleDelete() {
		if (!deletingNotif) return;
		isDeleting = true;
		try {
			await notificationsApi.delete(deletingNotif.id);
			deleteOpen = false;
			deletingNotif = null;
			await notifications.refetch();
		} catch (e) {
			console.error("Failed to delete notification channel:", e);
		} finally {
			isDeleting = false;
		}
	}

	async function handleTest(notif: Notification) {
		isTesting = true;
		testingNotif = notif;
		testResult = null;
		try {
			const result = await notificationsApi.test(notif.id);
			testResult = result;
		} catch (e) {
			testResult = { ok: false };
			console.error("Test notification failed:", e);
		} finally {
			isTesting = false;
			setTimeout(() => {
				testResult = null;
				testingNotif = null;
			}, 3000);
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Notifications</h1>
				<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
					<DialogTrigger>
						<Button>
							<Plus class="size-4" />
							Add Channel
						</Button>
					</DialogTrigger>
					<DialogContent class="sm:max-w-md">
						<DialogHeader>
							<DialogTitle>Add Notification Channel</DialogTitle>
							<DialogDescription>Configure where to send deployment alerts and notifications.</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="notif-name">Name</Label>
								<Input id="notif-name" placeholder="prod-alerts" bind:value={formName} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="notif-type">Type</Label>
								<select
									id="notif-type"
									class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none"
									bind:value={formType}
								>
									<option value="slack">Slack</option>
									<option value="discord">Discord</option>
									<option value="telegram">Telegram</option>
									<option value="email">Email</option>
									<option value="webhook">Webhook</option>
									<option value="gotify">Gotify</option>
									<option value="ntfy">ntfy</option>
								</select>
							</div>

							{#if formType === "slack"}
								<div class="flex flex-col gap-2">
									<Label for="notif-slack-url">Slack Webhook URL</Label>
									<Input id="notif-slack-url" placeholder="https://hooks.slack.com/services/..." bind:value={formWebhookUrl} />
								</div>
							{:else if formType === "discord"}
								<div class="flex flex-col gap-2">
									<Label for="notif-discord-url">Discord Webhook URL</Label>
									<Input id="notif-discord-url" placeholder="https://discord.com/api/webhooks/..." bind:value={formWebhookUrl} />
								</div>
							{:else if formType === "telegram"}
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-tg-chat">Chat ID</Label>
										<Input id="notif-tg-chat" placeholder="-1001234567890" bind:value={formTelegramChatId} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-tg-token">Bot Token</Label>
										<Input id="notif-tg-token" type="password" placeholder="123456:ABC-DEF..." bind:value={formTelegramBotToken} />
									</div>
								</div>
							{:else if formType === "email"}
								<div class="flex flex-col gap-2">
									<Label for="notif-email">Email Address</Label>
									<Input id="notif-email" type="email" placeholder="alerts@example.com" bind:value={formEmailAddress} />
								</div>
							{:else if formType === "webhook"}
								<div class="flex flex-col gap-2">
									<Label for="notif-webhook-url">Webhook URL</Label>
									<Input id="notif-webhook-url" placeholder="https://example.com/webhook" bind:value={formWebhookUrl} />
								</div>
							{:else if formType === "gotify"}
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-gotify-url">Gotify URL</Label>
										<Input id="notif-gotify-url" placeholder="https://gotify.example.com" bind:value={formGotifyUrl} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-gotify-token">App Token</Label>
										<Input id="notif-gotify-token" type="password" placeholder="your-token" bind:value={formGotifyToken} />
									</div>
								</div>
							{:else if formType === "ntfy"}
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-ntfy-url">ntfy URL</Label>
										<Input id="notif-ntfy-url" placeholder="https://ntfy.sh" bind:value={formNtfyUrl} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-ntfy-topic">Topic</Label>
										<Input id="notif-ntfy-topic" placeholder="my-topic" bind:value={formNtfyTopic} />
									</div>
								</div>
							{/if}
						</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={handleCreate} disabled={!isFormValid() || isCreating}>
								{isCreating ? "Adding..." : "Add Channel"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			{#if testResult}
				<div class="rounded-lg border px-4 py-3 text-sm {testResult.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700' : 'bg-red-50 border-red-200 text-red-700'}">
					{testResult.ok ? 'Test notification sent successfully.' : 'Test notification failed.'}
				</div>
			{/if}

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
					{#each notifications.data as notif (notif.id)}
						<div class="rounded-xl border bg-transparent hover:bg-border/50 transition-colors p-5 flex items-center justify-between">
							<div class="flex items-center gap-4">
								<div class="size-10 rounded-lg bg-muted flex items-center justify-center">
									{#if typeIcon[notif.notification_type]}
										{@const Icon = typeIcon[notif.notification_type]}
										<Icon class="size-5 text-muted-foreground" />
									{:else}
										<Bell class="size-5 text-muted-foreground" />
									{/if}
								</div>
								<div class="flex flex-col">
									<span class="text-sm font-medium">{notif.name}</span>
									<span class="text-xs px-1.5 py-0.5 rounded-full w-fit mt-1 {typeBadge[notif.notification_type] ?? 'bg-muted text-muted-foreground'}">
										{notif.notification_type}
									</span>
								</div>
							</div>
							<div class="flex items-center gap-3">
								<div class="flex items-center gap-2 text-xs text-muted-foreground">
									{#if notif.app_deploy}
										<span class="px-2 py-0.5 rounded bg-emerald-50 text-emerald-700">Deploy</span>
									{/if}
									{#if notif.app_build_error}
										<span class="px-2 py-0.5 rounded bg-red-50 text-red-700">Build Error</span>
									{/if}
									{#if notif.database_backup}
										<span class="px-2 py-0.5 rounded bg-blue-50 text-blue-700">DB Backup</span>
									{/if}
								</div>
								<DropdownMenu>
									<DropdownMenuTrigger>
										<Button variant="ghost" size="icon" class="size-8">
											<MoreVertical class="size-4" />
										</Button>
									</DropdownMenuTrigger>
									<DropdownMenuContent align="end">
										<DropdownMenuItem onclick={() => handleTest(notif)} disabled={isTesting}>
											<Send class="size-4 mr-2" />
											{isTesting && testingNotif?.id === notif.id ? "Sending..." : "Test"}
										</DropdownMenuItem>
										<DropdownMenuItem class="text-red-600 focus:text-red-600" onclick={() => { deletingNotif = notif; deleteOpen = true; }}>
											<Trash2 class="size-4 mr-2" />
											Delete
										</DropdownMenuItem>
									</DropdownMenuContent>
								</DropdownMenu>
							</div>
						</div>
					{/each}
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={deleteOpen} onOpenChange={(v) => deleteOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Notification Channel</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deletingNotif?.name}"? You will stop receiving alerts on this channel.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={handleDelete} disabled={isDeleting}>
				{isDeleting ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
