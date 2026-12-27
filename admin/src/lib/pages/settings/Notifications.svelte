<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import AlertHistory from "$lib/components/shared/AlertHistory.svelte";
	import NotificationExtras from "$lib/components/shared/NotificationExtras.svelte";
	import ProjectPicker from "$lib/components/shared/ProjectPicker.svelte";
	import { Textarea } from "$lib/components/ui/textarea";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import { Plus, MoreVertical, Trash2, Bell, MessageSquare, Send, Megaphone, Webhook, Radio, Mail, Settings2 } from "lucide-svelte";
	import {
		notificationsApi,
		parseEnvLines,
		NOTIFICATION_TYPES,
		type Notification,
		type NotificationChannelBody,
		type NotificationEventFlags,
		type NotificationEventKey,
	} from "$lib/api/client";

	let createOpen = $state(false);
	let deleteOpen = $state(false);
	let deletingNotif: Notification | null = $state(null);
	let isCreating = $state(false);
	let isDeleting = $state(false);
	let isTesting = $state(false);
	let testingNotif: Notification | null = $state(null);
	let testResult = $state<{ ok: boolean } | null>(null);
	let createError = $state<string | null>(null);

	let editOpen = $state(false);
	let editProjects = $state<string[]>([]);
	let limitedToNothing = $state(false);
	let sendAllProjects = $state(false);
	let editingNotif: Notification | null = $state(null);
	let eventsError = $state<string | null>(null);
	let isSavingEvents = $state(false);
	// Every event a channel can receive (NTF-005 and the catalog of P13.S01). The list names each
	// flag of `NotificationEventFlags`, so an event the API adds fails the typecheck until it is
	// named here, with a toggle of its own.
	type EventText = Record<NotificationEventKey, { label: string; description: string }>;
	const EVENTS = {
		app_deploy: { label: "App Deploy", description: "Trigger the action when an app is deployed." },
		app_build_error: { label: "App Build Error", description: "Trigger the action when the build fails." },
		database_backup: { label: "Database Backup", description: "Trigger the action when a database backup is created." },
		server_backup: { label: "Oxploy Backup", description: "Trigger the action when a web-server backup is created." },
		volume_backup: { label: "Volume Backup", description: "Trigger the action when a volume backup is created." },
		server_restart: { label: "Server Restart", description: "Trigger the action when the server restarts." },
		docker_cleanup: { label: "Docker Cleanup", description: "Trigger the action when a docker cleanup runs." },
		server_threshold: { label: "Server Threshold", description: "Trigger the action when a server metric crosses its threshold." },
		container_status_changed: { label: "Container Status Changed", description: "Trigger the action when the status of a container changes." },
		restart_limit_reached: { label: "Restart Limit Reached", description: "Trigger the action when a resource is stopped because it reached its restart limit." },
		image_update_available: { label: "Image Update Available", description: "Trigger the action when a newer image exists for an application that checks for one." },
		server_updates_pending: { label: "Server Updates Pending", description: "Trigger the action when a server has package updates waiting." },
		cloud_provision_failed: { label: "Cloud Provision Failed", description: "Trigger the action when making a server at a cloud provider fails." },
		proxy_outdated: { label: "Proxy Outdated", description: "Trigger the action when the proxy of a server runs an older version than the recommended one." },
		proxy_down: { label: "Proxy Down", description: "Trigger the action when the proxy of a server stopped answering and the watchdog restarted it." },
		app_unhealthy: { label: "App Unhealthy", description: "Trigger the action when the health monitor restarted an application, or stopped restarting it at the limit." },
		backup_failed: { label: "Backup Failed", description: "Trigger the action when a backup failed, or a schedule made none in time." },
		server_unreachable: { label: "Server Unreachable", description: "Trigger the action when a server stops answering its check, and when it answers again." },
		high_disk_usage: { label: "High Disk Usage", description: "Trigger the action when the disk of a server is fuller than its threshold." },
		certificate_expiring: { label: "Certificate Expiring", description: "Trigger the action when a certificate of the proxy runs out in less than 14 days." },
		api_token_expiring: { label: "API Token Expiring", description: "Trigger the action when an API token runs out in less than 7 days." },
		scheduled_task: { label: "Scheduled Task", description: "Trigger the action when a scheduled task finished, well or badly." },
		swarm_unhealthy: { label: "Swarm Unhealthy", description: "Trigger the action when Docker Swarm has unhealthy nodes or degraded services." },
		version_mismatch: { label: "Version Mismatch", description: "Trigger the action when the version of a server agent or component differs from the panel's." },
		weekly_digest: { label: "Weekly Digest", description: "Send the summary of the week to the channel, on its schedule." },
		security_alert: { label: "Security Alert", description: "Tell the channel about sign-ins from a new address, repeated failed sign-ins, a second factor turned off, new administrators and API keys, single sign-on and role changes, and impersonation." },
		observability_alarm: { label: "Observability Alarm", description: "Tell the channel when an application-observability alarm fires (uptime, cron, or error rule) and when it resolves." },
	} satisfies EventText;
	const eventLabels = Object.entries(EVENTS) as [NotificationEventKey, EventText[NotificationEventKey]][];

	function flagsOf(on: (key: NotificationEventKey) => boolean): NotificationEventFlags {
		return Object.fromEntries(eventLabels.map(([key]) => [key, on(key)])) as NotificationEventFlags;
	}

	// A channel added here starts with the two events it has received until now: the page sent
	// the eight it showed as off, and left the rest to the API, which gives a new channel these
	// two alone. Every event is sent from now on, so what the dialog shows is what is saved.
	const newChannelFlags = () =>
		flagsOf((key) => key === "container_status_changed" || key === "restart_limit_reached");

	let editFlags = $state<NotificationEventFlags>(flagsOf(() => false));

	// ── create-form state (typed per-channel bodies, plan task 4) ──
	let formName = $state("");
	let formType = $state<string>("slack");
	let formWebhookUrl = $state("");
	let formChannel = $state("");
	let formBotToken = $state("");
	let formChatId = $state("");
	let formThreadIds = $state("");
	let tgEditOpen = $state(false);
	let tgEditing: Notification | null = $state(null);
	let tgBotToken = $state("");
	let tgChatId = $state("");
	let tgThreadIds = $state("");
	let tgError = $state<string | null>(null);
	let isSavingThreads = $state(false);
	let formSmtpServer = $state("");
	let formSmtpPort = $state("587");
	let formSmtpUser = $state("");
	let formSmtpPassword = $state("");
	let formFromAddress = $state("");
	let formToAddresses = $state("");
	let formApiKey = $state("");
	let formServerUrl = $state("");
	let formAppToken = $state("");
	let formTopic = $state("");
	let formAccessToken = $state("");
	let formUsername = $state("");
	let formUserKey = $state("");
	let formEndpoint = $state("");
	let formHeaders = $state("");

	let createFlags = $state<NotificationEventFlags>(newChannelFlags());

	function openTelegramThreads(notif: Notification) {
		tgEditing = notif;
		tgBotToken = "";
		tgChatId = "";
		tgThreadIds = "";
		tgError = null;
		tgEditOpen = true;
	}

	async function handleSaveThreads() {
		if (!tgEditing || !tgBotToken.trim() || !tgChatId.trim()) {
			tgError = "The bot token and the chat id are asked again: the API never reads them back.";
			return;
		}
		isSavingThreads = true;
		tgError = null;
		try {
			await notificationsApi.updateTelegram(tgEditing.id, {
				name: tgEditing.name,
				bot_token: tgBotToken.trim(),
				chat_id: tgChatId.trim(),
				event_thread_ids: parseEnvLines(tgThreadIds),
			});
			tgEditOpen = false;
		} catch (err) {
			tgError = err instanceof Error ? err.message : "Failed to save the Telegram threads";
		} finally {
			isSavingThreads = false;
		}
	}
	const notifications = useQuery(() => notificationsApi.list());

	const typeIcon: Record<string, typeof Bell> = {
		slack: MessageSquare,
		telegram: Send,
		discord: Megaphone,
		email: Mail,
		resend: Mail,
		webhook: Webhook,
		custom: Webhook,
		gotify: Radio,
		ntfy: Bell,
		mattermost: MessageSquare,
		lark: Megaphone,
		teams: Megaphone,
		pushover: Bell,
	};

	const typeBadge: Record<string, string> = {
		slack: "bg-purple-100 text-purple-700",
		telegram: "bg-blue-100 text-blue-700",
		discord: "bg-indigo-100 text-indigo-700",
		email: "bg-amber-100 text-amber-700",
		resend: "bg-amber-100 text-amber-700",
		webhook: "bg-gray-100 text-gray-700",
		custom: "bg-gray-100 text-gray-700",
		gotify: "bg-emerald-100 text-emerald-700",
		ntfy: "bg-orange-100 text-orange-700",
		mattermost: "bg-blue-100 text-blue-700",
		lark: "bg-teal-100 text-teal-700",
		teams: "bg-indigo-100 text-indigo-700",
		pushover: "bg-orange-100 text-orange-700",
	};

	const typeLabel: Record<string, string> = {
		slack: "Slack",
		discord: "Discord",
		telegram: "Telegram",
		email: "Email (SMTP)",
		resend: "Resend",
		gotify: "Gotify",
		ntfy: "ntfy",
		mattermost: "Mattermost",
		pushover: "Pushover",
		custom: "Custom Webhook",
		lark: "Lark",
		teams: "Microsoft Teams",
	};

	function splitAddresses(value: string): string[] {
		return value.split(",").map((s) => s.trim()).filter(Boolean);
	}

	function resetCreateForm() {
		formName = "";
		formType = "slack";
		formWebhookUrl = "";
		formChannel = "";
		formBotToken = "";
		formChatId = "";
		formThreadIds = "";
		formSmtpServer = "";
		formSmtpPort = "587";
		formSmtpUser = "";
		formSmtpPassword = "";
		formFromAddress = "";
		formToAddresses = "";
		formApiKey = "";
		formServerUrl = "";
		formAppToken = "";
		formTopic = "";
		formAccessToken = "";
		formUsername = "";
		formUserKey = "";
		formEndpoint = "";
		formHeaders = "";
		createFlags = newChannelFlags();
		createError = null;
	}

	function buildCreateBody(): NotificationChannelBody | null {
		const name = formName.trim();
		if (!name) return null;
		switch (formType) {
			case "slack":
				return formWebhookUrl.trim() ? { type: "slack", name, webhook_url: formWebhookUrl.trim(), channel: formChannel.trim() || undefined } : null;
			case "discord":
				return formWebhookUrl.trim() ? { type: "discord", name, webhook_url: formWebhookUrl.trim() } : null;
			case "telegram":
				return formBotToken.trim() && formChatId.trim()
					? { type: "telegram", name, bot_token: formBotToken.trim(), chat_id: formChatId.trim(), ...(Object.keys(parseEnvLines(formThreadIds)).length ? { event_thread_ids: parseEnvLines(formThreadIds) } : {}) }
					: null;
			case "email": {
				const to = splitAddresses(formToAddresses);
				return formSmtpServer.trim() && formFromAddress.trim() && to.length
					? {
							type: "email", name,
							smtp_server: formSmtpServer.trim(),
							smtp_port: Number(formSmtpPort) || 587,
							username: formSmtpUser.trim(),
							password: formSmtpPassword,
							from_address: formFromAddress.trim(),
							to_addresses: to,
						}
					: null;
			}
			case "resend": {
				const to = splitAddresses(formToAddresses);
				return formApiKey.trim() && formFromAddress.trim() && to.length
					? { type: "resend", name, api_key: formApiKey.trim(), from_address: formFromAddress.trim(), to_addresses: to }
					: null;
			}
			case "gotify":
				return formServerUrl.trim() && formAppToken.trim()
					? { type: "gotify", name, server_url: formServerUrl.trim(), app_token: formAppToken.trim() }
					: null;
			case "ntfy":
				return formServerUrl.trim() && formTopic.trim()
					? { type: "ntfy", name, server_url: formServerUrl.trim(), topic: formTopic.trim(), access_token: formAccessToken.trim() || undefined }
					: null;
			case "mattermost":
				return formWebhookUrl.trim()
					? { type: "mattermost", name, webhook_url: formWebhookUrl.trim(), channel: formChannel.trim() || undefined, username: formUsername.trim() || undefined }
					: null;
			case "pushover":
				return formUserKey.trim() && formAppToken.trim()
					? { type: "pushover", name, user_key: formUserKey.trim(), api_token: formAppToken.trim() }
					: null;
			case "custom": {
				if (!formEndpoint.trim()) return null;
				let headers: Record<string, string> | undefined;
				const raw = formHeaders.trim();
				if (raw) {
					try {
						headers = JSON.parse(raw) as Record<string, string>;
					} catch {
						return null;
					}
				}
				return { type: "custom", name, endpoint: formEndpoint.trim(), headers };
			}
			case "lark":
				return formWebhookUrl.trim() ? { type: "lark", name, webhook_url: formWebhookUrl.trim() } : null;
			case "teams":
				return formWebhookUrl.trim() ? { type: "teams", name, webhook_url: formWebhookUrl.trim() } : null;
			default:
				return null;
		}
	}

	function isFormValid(): boolean {
		return buildCreateBody() !== null;
	}

	async function handleCreate() {
		const body = buildCreateBody();
		if (!body) return;
		isCreating = true;
		createError = null;
		try {
			// The channel is created with the events ticked, in one request.
			await notificationsApi.createChannel(body, createFlags);
			createOpen = false;
			resetCreateForm();
			await notifications.refetch();
		} catch (e) {
			createError = e instanceof Error ? e.message : "Failed to create the channel.";
		} finally {
			isCreating = false;
		}
	}

	function openEdit(notif: Notification) {
		editingNotif = notif;
		// The switches show what is saved, so that a save sends every event back as it was, but
		// for the ones changed here.
		editFlags = flagsOf((key) => notif[key]);
		editProjects = notif.project_ids ?? [];
		limitedToNothing = notif.project_ids?.length === 0;
		sendAllProjects = false;
		eventsError = null;
		editOpen = true;
	}

	async function handleSaveEvents() {
		if (!editingNotif) return;
		isSavingEvents = true;
		eventsError = null;
		try {
			const keepNothing = limitedToNothing && !sendAllProjects && editProjects.length === 0;
			await notificationsApi.updateEvents(editingNotif.id, { ...editFlags, project_ids: keepNothing ? undefined : editProjects });
			editOpen = false;
			editingNotif = null;
			await notifications.refetch();
		} catch (e) {
			eventsError = e instanceof Error ? e.message : "Failed to update the events.";
		} finally {
			isSavingEvents = false;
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

{#snippet eventToggles(flags: NotificationEventFlags)}
	<div class="grid md:grid-cols-2 gap-4">
		{#each eventLabels as [key, evt] (key)}
			<div class="flex flex-row items-center justify-between rounded-lg border p-3 shadow-xs gap-2">
				<div class="space-y-0.5">
					<span class="text-sm font-medium leading-none">{evt.label}</span>
					<p class="text-xs text-muted-foreground">{evt.description}</p>
				</div>
				<button
					type="button"
					role="switch"
					aria-checked={flags[key]}
					aria-label={evt.label}
					class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 {flags[key] ? 'bg-primary' : 'bg-input'}"
					onclick={() => (flags[key] = !flags[key])}
				>
					<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg ring-0 transition-transform {flags[key] ? 'translate-x-4' : 'translate-x-0'}"></span>
				</button>
			</div>
		{/each}
	</div>
{/snippet}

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
									{#each NOTIFICATION_TYPES as t (t)}
										<option value={t}>{typeLabel[t] ?? t}</option>
									{/each}
								</select>
							</div>

							{#if formType === "slack"}
								<div class="flex flex-col gap-2">
									<Label for="notif-slack-url">Slack Webhook URL</Label>
									<Input id="notif-slack-url" placeholder="https://hooks.slack.com/services/..." bind:value={formWebhookUrl} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-slack-channel">Channel (optional)</Label>
									<Input id="notif-slack-channel" placeholder="#alerts" bind:value={formChannel} />
								</div>
							{:else if formType === "discord"}
								<div class="flex flex-col gap-2">
									<Label for="notif-discord-url">Discord Webhook URL</Label>
									<Input id="notif-discord-url" placeholder="https://discord.com/api/webhooks/..." bind:value={formWebhookUrl} />
								</div>
							{:else if formType === "telegram"}
								<div class="flex flex-col gap-2">
									<Label for="notif-tg-token">Bot Token</Label>
									<Input id="notif-tg-token" type="password" placeholder="123456:ABC-DEF..." bind:value={formBotToken} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-tg-chat">Chat ID</Label>
									<Input id="notif-tg-chat" placeholder="-1001234567890" bind:value={formChatId} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-tg-threads">Thread per event (optional)</Label>
									<Textarea id="notif-tg-threads" placeholder="app_deploy=42" bind:value={formThreadIds} />
									<p class="text-xs text-muted-foreground">One event=thread id a line. An event below lands in its forum topic instead of the chat.</p>
								</div>
							{:else if formType === "email"}
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-smtp-server">SMTP Server</Label>
										<Input id="notif-smtp-server" placeholder="smtp.example.com" bind:value={formSmtpServer} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-smtp-port">SMTP Port</Label>
										<Input id="notif-smtp-port" type="number" placeholder="587" bind:value={formSmtpPort} />
									</div>
								</div>
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-smtp-user">Username</Label>
										<Input id="notif-smtp-user" placeholder="alerts@example.com" bind:value={formSmtpUser} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-smtp-pass">Password</Label>
										<Input id="notif-smtp-pass" type="password" bind:value={formSmtpPassword} />
									</div>
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-from">From Address</Label>
									<Input id="notif-from" type="email" placeholder="alerts@example.com" bind:value={formFromAddress} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-to">To Addresses (comma-separated)</Label>
									<Input id="notif-to" placeholder="oncall@example.com, ops@example.com" bind:value={formToAddresses} />
								</div>
							{:else if formType === "resend"}
								<div class="flex flex-col gap-2">
									<Label for="notif-resend-key">API Key</Label>
									<Input id="notif-resend-key" type="password" placeholder="re_..." bind:value={formApiKey} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-resend-from">From Address</Label>
									<Input id="notif-resend-from" type="email" placeholder="alerts@example.com" bind:value={formFromAddress} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-resend-to">To Addresses (comma-separated)</Label>
									<Input id="notif-resend-to" placeholder="oncall@example.com, ops@example.com" bind:value={formToAddresses} />
								</div>
							{:else if formType === "gotify"}
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-gotify-url">Gotify URL</Label>
										<Input id="notif-gotify-url" placeholder="https://gotify.example.com" bind:value={formServerUrl} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-gotify-token">App Token</Label>
										<Input id="notif-gotify-token" type="password" placeholder="your-token" bind:value={formAppToken} />
									</div>
								</div>
							{:else if formType === "ntfy"}
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-ntfy-url">ntfy URL</Label>
										<Input id="notif-ntfy-url" placeholder="https://ntfy.sh" bind:value={formServerUrl} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-ntfy-topic">Topic</Label>
										<Input id="notif-ntfy-topic" placeholder="my-topic" bind:value={formTopic} />
									</div>
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-ntfy-token">Access Token (optional)</Label>
									<Input id="notif-ntfy-token" type="password" bind:value={formAccessToken} />
								</div>
							{:else if formType === "mattermost"}
								<div class="flex flex-col gap-2">
									<Label for="notif-mm-url">Mattermost Webhook URL</Label>
									<Input id="notif-mm-url" placeholder="https://mattermost.example.com/hooks/..." bind:value={formWebhookUrl} />
								</div>
								<div class="grid grid-cols-2 gap-3">
									<div class="flex flex-col gap-2">
										<Label for="notif-mm-channel">Channel (optional)</Label>
										<Input id="notif-mm-channel" placeholder="alerts" bind:value={formChannel} />
									</div>
									<div class="flex flex-col gap-2">
										<Label for="notif-mm-username">Username (optional)</Label>
										<Input id="notif-mm-username" placeholder="bot" bind:value={formUsername} />
									</div>
								</div>
							{:else if formType === "pushover"}
								<div class="flex flex-col gap-2">
									<Label for="notif-po-user-key">User Key</Label>
									<Input id="notif-po-user-key" bind:value={formUserKey} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-po-token">API Token</Label>
									<Input id="notif-po-token" type="password" bind:value={formAppToken} />
								</div>
							{:else if formType === "custom"}
								<div class="flex flex-col gap-2">
									<Label for="notif-custom-endpoint">Endpoint</Label>
									<Input id="notif-custom-endpoint" placeholder="https://example.com/webhook" bind:value={formEndpoint} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="notif-custom-headers">Headers (JSON, optional)</Label>
	<Input id="notif-custom-headers" placeholder="JSON object, e.g. X-Custom: value" bind:value={formHeaders} />
								</div>
							{:else if formType === "lark"}
								<div class="flex flex-col gap-2">
									<Label for="notif-lark-url">Lark Webhook URL</Label>
									<Input id="notif-lark-url" placeholder="https://open.larksuite.com/open-apis/bot/v2/hook/..." bind:value={formWebhookUrl} />
								</div>
							{:else if formType === "teams"}
								<div class="flex flex-col gap-2">
									<Label for="notif-teams-url">Teams Webhook URL</Label>
									<Input id="notif-teams-url" placeholder="https://outlook.office.com/webhook/..." bind:value={formWebhookUrl} />
								</div>
							{/if}

							<div class="flex flex-col gap-4 pt-2 border-t">
								<span class="text-lg font-semibold leading-none tracking-tight">Select the actions.</span>
								{@render eventToggles(createFlags)}
							</div>
						</div>
						<DialogFooter>
							{#if createError}
								<p role="alert" class="text-sm text-destructive">{createError}</p>
							{/if}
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
						<p class="text-xs text-muted-foreground mt-1">Add a Slack, Discord, Telegram, Teams, or email channel for alerts.</p>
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
									{#if notif.project_ids?.length === 0}
										<span class="text-xs text-destructive">Limited to deleted projects: no project events</span>
									{/if}
									<span class="text-xs text-muted-foreground">
										{eventLabels.filter(([key]) => notif[key]).length} of {eventLabels.length} events on
									</span>
									<span class="text-xs px-1.5 py-0.5 rounded-full w-fit mt-1 {typeBadge[notif.notification_type] ?? 'bg-muted text-muted-foreground'}">
										{notif.notification_type}
									</span>
								</div>
							</div>
							<div class="flex items-center gap-3">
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
										{#if notif.notification_type === "telegram"}<DropdownMenuItem onclick={() => openTelegramThreads(notif)}><Send class="size-4 mr-2" />Telegram threads</DropdownMenuItem>{/if}
										<DropdownMenuItem onclick={() => openEdit(notif)}>
											<Settings2 class="size-4 mr-2" />
											Edit Events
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

		<AlertHistory />

		<NotificationExtras channels={notifications.data ?? []} />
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

<Dialog open={editOpen} onOpenChange={(v) => editOpen = v}>
	<DialogContent class="sm:max-w-2xl">
		<DialogHeader>
			<DialogTitle>Edit Notification Events</DialogTitle>
			<DialogDescription>
				Choose which events trigger a notification on "{editingNotif?.name}".
			</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			{@render eventToggles(editFlags)}
			{#if limitedToNothing}
				<p role="alert" class="text-sm text-destructive">The projects this channel was limited to were deleted, so it gets no project events. Choose projects, or send those of all projects.</p>
				<label class="flex items-center gap-2 text-sm">
					<input type="checkbox" bind:checked={sendAllProjects} disabled={editProjects.length > 0} />
					Send the events of all projects
				</label>
			{:else}
				<p class="text-sm text-muted-foreground">Send project events of these projects only. None chosen means all projects.</p>
			{/if}
			<ProjectPicker bind:projects={editProjects} />
		</div>
		<DialogFooter>
			{#if eventsError}
				<p role="alert" class="text-sm text-destructive">{eventsError}</p>
			{/if}
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button onclick={handleSaveEvents} disabled={isSavingEvents}>
				{isSavingEvents ? "Saving..." : "Save"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={tgEditOpen} onOpenChange={(v) => (tgEditOpen = v)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Telegram threads of "{tgEditing?.name}"</DialogTitle>
			<DialogDescription>The thread each event lands in. The bot token is asked again: the API never reads it back.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="tg-token">Bot Token</Label>
				<Input id="tg-token" type="password" placeholder="123456:ABC-DEF..." bind:value={tgBotToken} />
			</div>
			<div class="flex flex-col gap-2">
				<Label for="tg-chat">Chat ID</Label>
				<Input id="tg-chat" placeholder="-1001234567890" bind:value={tgChatId} />
			</div>
			<div class="flex flex-col gap-2">
				<Label for="tg-threads">Thread per event</Label>
				<Textarea id="tg-threads" placeholder="app_deploy=42" bind:value={tgThreadIds} />
				<p class="text-xs text-muted-foreground">One event=thread id a line. A blank value clears that event's thread.</p>
			</div>
			{#if tgError}<p role="alert" class="text-sm text-destructive">{tgError}</p>{/if}
		</div>
		<DialogFooter>
			<DialogClose><Button variant="outline">Cancel</Button></DialogClose>
			<Button onclick={handleSaveThreads} disabled={isSavingThreads}>{isSavingThreads ? "Saving..." : "Save threads"}</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
