//! Notification dispatcher for routing messages to registered channels.

use std::collections::{BTreeMap, HashMap};

use tracing::instrument;

use crate::channels::{
    DiscordSender, EmailConfig, EmailSender, GotifySender, LarkSender, MattermostSender,
    NotificationSender, NtfySender, PushoverSender, ResendSender, SlackSender, TeamsSender,
    TelegramSender, WebhookSender,
};
use crate::error::NotificationError;
use crate::types::{NotificationChannel, NotificationEvent, NotificationMessage};

/// Dispatches notifications to registered channel senders.
///
/// Each channel can have multiple named instances registered. Use
/// [`register`](Self::register) to add a sender, then [`send`](Self::send) or
/// [`send_to`](Self::send_to) to dispatch messages.
pub struct NotificationDispatcher {
    http_client: reqwest::Client,
    senders: HashMap<(NotificationChannel, String), Box<dyn NotificationSender>>,
}

impl std::fmt::Debug for NotificationDispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotificationDispatcher")
            .field("channels", &self.registered_channels())
            .finish_non_exhaustive()
    }
}

impl NotificationDispatcher {
    /// Create a new dispatcher with a default HTTP client.
    ///
    /// The default client follows no redirects and times out in 30
    /// seconds (P18.S01): a configured destination that answers with a
    /// redirect used to be followed anywhere, including to an internal
    /// or link-local address the URL guard refuses unsigned, and a
    /// destination that never answers held the dispatch open. Real
    /// webhook endpoints answer the POST directly; a 3xx now surfaces
    /// as the sender's HTTP error instead of a silent follow.
    #[must_use]
    pub fn new() -> Self {
        let http_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http_client, senders: HashMap::new() }
    }

    /// Create a new dispatcher with a custom HTTP client.
    #[must_use]
    pub fn with_client(http_client: reqwest::Client) -> Self {
        Self { http_client, senders: HashMap::new() }
    }

    /// Register a pre-built sender under a unique name.
    ///
    /// Replaces any existing sender for the same `(channel, name)` pair.
    pub fn register(
        &mut self,
        channel: NotificationChannel,
        name: impl Into<String>,
        sender: Box<dyn NotificationSender>,
    ) {
        self.senders.insert((channel, name.into()), sender);
    }

    /// Register a Slack sender with the given configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_slack(
        &mut self,
        name: impl Into<String>,
        webhook_url: impl Into<String>,
        channel: Option<impl Into<String>>,
    ) -> Result<(), NotificationError> {
        let sender = SlackSender::new(self.http_client.clone(), webhook_url, channel)?;
        self.register(NotificationChannel::Slack, name, Box::new(sender));
        Ok(())
    }

    /// Register a Telegram sender with the given configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_telegram(
        &mut self,
        name: impl Into<String>,
        bot_token: impl Into<String>,
        chat_id: impl Into<String>,
        message_thread_id: Option<impl Into<String>>,
    ) -> Result<(), NotificationError> {
        self.register_telegram_with_event_threads(
            name,
            bot_token,
            chat_id,
            message_thread_id,
            BTreeMap::new(),
        )
    }

    /// Register a Telegram sender with per-event forum topic thread IDs (NTF-026).
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_telegram_with_event_threads(
        &mut self,
        name: impl Into<String>,
        bot_token: impl Into<String>,
        chat_id: impl Into<String>,
        message_thread_id: Option<impl Into<String>>,
        event_thread_ids: BTreeMap<NotificationEvent, String>,
    ) -> Result<(), NotificationError> {
        let sender =
            TelegramSender::new(self.http_client.clone(), bot_token, chat_id, message_thread_id)?
                .with_event_thread_ids(event_thread_ids);
        self.register(NotificationChannel::Telegram, name, Box::new(sender));
        Ok(())
    }

    /// Register a Discord sender with the given configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_discord(
        &mut self,
        name: impl Into<String>,
        webhook_url: impl Into<String>,
    ) -> Result<(), NotificationError> {
        let sender = DiscordSender::new(self.http_client.clone(), webhook_url)?;
        self.register(NotificationChannel::Discord, name, Box::new(sender));
        Ok(())
    }

    /// Register an Email sender with the given configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_email(
        &mut self,
        name: impl Into<String>,
        config: EmailConfig,
    ) -> Result<(), NotificationError> {
        let sender = EmailSender::new(config)?;
        self.register(NotificationChannel::Email, name, Box::new(sender));
        Ok(())
    }

    /// Register a Gotify sender with the given configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_gotify(
        &mut self,
        name: impl Into<String>,
        server_url: impl Into<String>,
        app_token: impl Into<String>,
        priority: i32,
    ) -> Result<(), NotificationError> {
        let sender = GotifySender::new(self.http_client.clone(), server_url, app_token, priority)?;
        self.register(NotificationChannel::Gotify, name, Box::new(sender));
        Ok(())
    }

    /// Register an ntfy sender with the given configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_ntfy(
        &mut self,
        name: impl Into<String>,
        server_url: impl Into<String>,
        topic: impl Into<String>,
        access_token: Option<impl Into<String>>,
        priority: i32,
    ) -> Result<(), NotificationError> {
        let sender =
            NtfySender::new(self.http_client.clone(), server_url, topic, access_token, priority)?;
        self.register(NotificationChannel::Ntfy, name, Box::new(sender));
        Ok(())
    }

    /// Register a generic webhook sender with the given configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration is invalid.
    pub fn register_webhook(
        &mut self,
        name: impl Into<String>,
        endpoint: impl Into<String>,
        headers: std::collections::BTreeMap<String, String>,
    ) -> Result<(), NotificationError> {
        let sender = WebhookSender::new(self.http_client.clone(), endpoint, headers)?;
        self.register(NotificationChannel::Webhook, name, Box::new(sender));
        Ok(())
    }

    /// Register a Resend email sender.
    ///
    /// Sends via Resend's REST API (`POST https://api.resend.com/emails`).
    ///
    /// # Errors
    ///
    /// Returns an error if the API key or addresses are empty.
    pub fn register_resend(
        &mut self,
        name: impl Into<String>,
        api_key: impl Into<String>,
        from_address: impl Into<String>,
        to_addresses: Vec<String>,
    ) -> Result<(), NotificationError> {
        let api_key = api_key.into();
        let from_address = from_address.into();
        if api_key.is_empty() {
            return Err(NotificationError::config("resend", "API key is empty"));
        }
        if from_address.is_empty() {
            return Err(NotificationError::config("resend", "from address is empty"));
        }
        if to_addresses.is_empty() {
            return Err(NotificationError::config("resend", "no recipient addresses"));
        }
        let client = self.http_client.clone();
        let sender = ResendSender::new(client, api_key, from_address, to_addresses);
        self.register(NotificationChannel::Resend, name, Box::new(sender));
        Ok(())
    }

    /// Register a Mattermost incoming webhook sender (native payload).
    ///
    /// # Errors
    ///
    /// Returns an error if the webhook URL is empty.
    pub fn register_mattermost(
        &mut self,
        name: impl Into<String>,
        webhook_url: impl Into<String>,
    ) -> Result<(), NotificationError> {
        self.register_mattermost_with_identity(name, webhook_url, None::<String>, None::<String>)
    }

    /// Register a Mattermost sender with an explicit channel/username
    /// override (notifications-git task 7 — native Mattermost payload).
    ///
    /// # Errors
    ///
    /// Returns an error if the webhook URL is empty.
    pub fn register_mattermost_with_identity(
        &mut self,
        name: impl Into<String>,
        webhook_url: impl Into<String>,
        channel: Option<impl Into<String>>,
        username: Option<impl Into<String>>,
    ) -> Result<(), NotificationError> {
        let sender =
            MattermostSender::new(self.http_client.clone(), webhook_url, channel, username)?;
        self.register(NotificationChannel::Mattermost, name, Box::new(sender));
        Ok(())
    }

    /// Register a Lark/Feishu webhook sender (Card JSON 2.0 interactive card).
    ///
    /// # Errors
    ///
    /// Returns an error if the webhook URL is empty.
    pub fn register_lark(
        &mut self,
        name: impl Into<String>,
        webhook_url: impl Into<String>,
    ) -> Result<(), NotificationError> {
        let sender = LarkSender::new(self.http_client.clone(), webhook_url)?;
        self.register(NotificationChannel::Lark, name, Box::new(sender));
        Ok(())
    }

    /// Register a Microsoft Teams webhook sender (Workflows Adaptive Card v1.4).
    ///
    /// # Errors
    ///
    /// Returns an error if the webhook URL is empty.
    pub fn register_teams(
        &mut self,
        name: impl Into<String>,
        webhook_url: impl Into<String>,
    ) -> Result<(), NotificationError> {
        let sender = TeamsSender::new(self.http_client.clone(), webhook_url)?;
        self.register(NotificationChannel::Teams, name, Box::new(sender));
        Ok(())
    }

    /// Register a Pushover notification sender.
    ///
    /// # Errors
    ///
    /// Returns an error if user_key or api_token are empty.
    pub fn register_pushover(
        &mut self,
        name: impl Into<String>,
        user_key: impl Into<String>,
        api_token: impl Into<String>,
        priority: i32,
        retry: Option<i32>,
        expire: Option<i32>,
    ) -> Result<(), NotificationError> {
        let user_key = user_key.into();
        let api_token = api_token.into();
        if user_key.is_empty() {
            return Err(NotificationError::config("pushover", "user key is empty"));
        }
        if api_token.is_empty() {
            return Err(NotificationError::config("pushover", "API token is empty"));
        }
        let sender = PushoverSender::new(
            self.http_client.clone(),
            user_key,
            api_token,
            priority,
            retry,
            expire,
        );
        self.register(NotificationChannel::Pushover, name, Box::new(sender));
        Ok(())
    }

    /// Send a notification to a specific channel instance by name.
    ///
    /// # Errors
    ///
    /// Returns an error if no sender is registered for the given channel/name,
    /// or if the send operation itself fails.
    #[instrument(skip(self, message))]
    pub async fn send_to(
        &self,
        channel: NotificationChannel,
        name: &str,
        message: &NotificationMessage,
    ) -> Result<(), NotificationError> {
        let sender = self.senders.get(&(channel, name.to_string())).ok_or_else(|| {
            NotificationError::config(
                channel.as_str(),
                format!("no sender registered with name \"{name}\""),
            )
        })?;

        sender.send(message).await
    }

    /// Broadcast a notification to all registered senders of a specific channel type.
    ///
    /// Collects all errors encountered; returns the first one, but attempts to send
    /// to all registered senders before failing.
    ///
    /// # Errors
    ///
    /// Returns the first error encountered, if any.
    #[instrument(skip(self, message))]
    pub async fn send(
        &self,
        channel: NotificationChannel,
        message: &NotificationMessage,
    ) -> Vec<Result<(), NotificationError>> {
        let mut results = Vec::new();

        for ((ch, name), sender) in &self.senders {
            if *ch == channel {
                tracing::info!(channel = %ch, name = %name, "dispatching notification");
                let result = sender.send(message).await;
                if let Err(ref e) = result {
                    tracing::error!(channel = %ch, name = %name, error = %e, "notification failed");
                }
                results.push(result);
            }
        }

        results
    }

    /// Broadcast a notification to all registered senders regardless of channel.
    ///
    /// Useful when an event should be sent to every configured channel.
    #[instrument(skip(self, message))]
    pub async fn broadcast(
        &self,
        message: &NotificationMessage,
    ) -> Vec<(String, Result<(), NotificationError>)> {
        let mut results = Vec::new();

        for ((ch, name), sender) in &self.senders {
            let label = format!("{ch}:{name}");
            tracing::info!(channel = %ch, name = %name, "broadcasting notification");
            let result = sender.send(message).await;
            if let Err(ref e) = result {
                tracing::error!(channel = %ch, name = %name, error = %e, "notification failed");
            }
            results.push((label, result));
        }

        results
    }

    /// List all registered channel instances.
    #[must_use]
    pub fn registered_channels(&self) -> Vec<(NotificationChannel, String)> {
        self.senders.keys().map(|(ch, name)| (*ch, name.clone())).collect()
    }

    /// Check if any sender is registered for the given channel (any name).
    #[must_use]
    pub fn has_channel(&self, channel: NotificationChannel) -> bool {
        self.senders.keys().any(|(ch, _)| *ch == channel)
    }

    /// Remove a registered sender.
    ///
    /// Returns `true` if a sender was actually removed.
    pub fn unregister(&mut self, channel: NotificationChannel, name: &str) -> bool {
        self.senders.remove(&(channel, name.to_string())).is_some()
    }
}

impl Default for NotificationDispatcher {
    fn default() -> Self {
        Self::new()
    }
}
