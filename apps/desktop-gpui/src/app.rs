use crate::{
    copy::Language,
    server::{Admission, Failure, Installation, PendingAdmission, Server, Session},
    signaling,
    voice::{self, Command, Event, Peer},
};
use gpui::{
    AppContext, Context, Entity, FocusHandle, QuitMode, Task, Window, WindowOptions, px, size,
};
use gpui_component::{
    Root,
    input::{InputEvent, InputState, TextareaState},
};
use livekit::{PlayoutDeviceInfo, RecordingDeviceInfo};
use preferences::Preferences;
use push_to_talk::MicrophoneMode;
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc, time::Instant};
use tokio::{
    runtime::Handle,
    sync::{Notify, Semaphore, mpsc, watch},
};
use yapper_event_policy::Unread;
use yapper_voice_policy::MicrophoneReturn;

mod account;
mod appearance;
mod attachments;
mod attention;
mod chat;
mod chat_view;
mod drafts;
mod events;
mod file_storage;
mod global_key;
mod placement;
mod polls;
mod preferences;
mod push_to_talk;
mod reactions;
mod search;
mod staff;
mod view;

/// How many files upload at once. The server accepts three from one person.
const MAX_UPLOADS: usize = 2;

pub fn run() -> gpui::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    signaling::install();
    let handle = runtime.handle().clone();
    let startup_error = Rc::new(RefCell::new(None));
    let window_error = startup_error.clone();
    gpui_platform::application()
        .with_assets(appearance::Assets)
        // Otherwise the app would quit before `quit_after_last_window` finishes.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_component::init(cx);
            appearance::configure(cx);

            let announced = attention::Announced::default();
            attention::quit_after_last_window(announced.clone(), cx);

            let preferences = Preferences::load();
            let (bounds, display) = placement::restore(preferences.window.as_ref(), cx);
            let window_task = cx.open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    display_id: display,
                    window_min_size: Some(size(
                        px(placement::MIN_WIDTH),
                        px(placement::MIN_HEIGHT),
                    )),
                    ..Default::default()
                },
                |window, cx| {
                    let app = cx.new(|cx| {
                        let mut app = Yapper::new(window, cx, handle, preferences, announced);
                        app.open_last_server(window, cx);
                        app
                    });
                    cx.new(|cx| Root::new(app, window, cx))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(error) = window_task.await {
                    window_error.replace(Some(error));
                    cx.update(|cx| cx.quit());
                } else {
                    cx.update(|cx| cx.activate(true));
                }
            })
            .detach();
        });
    startup_error.take().map_or(Ok(()), Err)
}

struct Yapper {
    runtime: Handle,
    language: Language,
    preferences: Preferences,
    address: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    nickname: Entity<InputState>,
    invitation: Entity<InputState>,
    message_input: Entity<TextareaState>,
    staff_search: Entity<InputState>,
    search_input: Entity<InputState>,
    search_focus: FocusHandle,
    search: search::Search,
    target_focus: FocusHandle,
    target_pending: bool,
    highlight_target: bool,
    roles: Option<staff::Roles>,
    staff_revision: u64,
    voice_actions_request: u64,
    workspace_focus: FocusHandle,
    installation: Option<(Server, Installation)>,
    admission: Option<Admission>,
    pending_admission: Option<PendingAdmission>,
    catalog_task: Option<Task<()>>,
    catalog_refresh: Arc<Notify>,
    event_task: Option<Task<()>>,
    events_connected: bool,
    events_wake: Arc<Notify>,
    call: Option<Call>,
    chat: Option<chat::Chat>,
    inactive_chats: HashMap<String, chat::Chat>,
    chat_task: Option<Task<()>>,
    chat_refresh: Arc<Notify>,
    upload_slots: Arc<Semaphore>,
    /// Running and failed downloads by the file they save.
    downloads: HashMap<String, attachments::Download>,
    previews: attachments::Previews,
    /// Channels with messages from others that the user has not read on any device.
    unread: Unread<String>,
    report_task: Option<Task<()>>,
    verify_task: Option<Task<()>>,
    window_active: bool,
    /// The open channel got a message from someone else while the window was in the background.
    missed: Option<i64>,
    announced: attention::Announced,
    /// The number of channels in the window title.
    titled: usize,
    placement_task: Option<Task<()>>,
    microphone_mode: MicrophoneMode,
    global_key: Option<global_key::Listener>,
    channels_open: bool,
    show_sign_in_form: bool,
    switching_server: bool,
    switching_channel: Option<(Session, String, String)>,
    session_request_pending: bool,
    error: Option<Failure>,
}

struct Call {
    channel_id: String,
    commands: mpsc::UnboundedSender<Command>,
    microphone_intent: watch::Sender<Option<voice::ConnectionGeneration>>,
    connection: voice::ConnectionGeneration,
    name: String,
    peers: Vec<Peer>,
    microphones: Vec<RecordingDeviceInfo>,
    outputs: Vec<PlayoutDeviceInfo>,
    current_devices: voice::CurrentDevices,
    deafened: bool,
    state: CallState,
    can_publish: bool,
    microphone_active: bool,
    microphone_return: MicrophoneReturn,
}

#[derive(PartialEq, Eq)]
enum CallState {
    Joining,
    Connected,
    Reconnecting,
    Leaving,
}

impl Yapper {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        runtime: Handle,
        preferences: Preferences,
        announced: attention::Announced,
    ) -> Self {
        Self::watch_attention(window, cx);
        Self::watch_placement(window, cx);
        Self::watch_global_key(cx);
        appearance::apply_message_size(preferences.message_size(), cx);
        let language = match preferences.language.as_deref() {
            Some("pl") => Language::Polish,
            _ => Language::English,
        };
        let microphone_mode = MicrophoneMode::saved(&preferences);
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("voice.example.com"));
        let nickname = cx.new(|cx| InputState::new(window, cx));
        let invitation = cx.new(|cx| InputState::new(window, cx).masked(true));
        let username = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        // Enter does what the button below the field does.
        type Submit = fn(&mut Yapper, &mut Window, &mut Context<Yapper>);
        for (input, submit) in [
            (&address, Self::connect as Submit),
            (&nickname, Self::admit),
            (&invitation, Self::admit),
            (&username, Self::sign_in),
            (&password, Self::sign_in),
        ] {
            cx.subscribe_in(input, window, move |app, _, event, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        ..
                    }
                ) && !app.session_request_pending
                {
                    submit(app, window, cx);
                }
            })
            .detach();
        }
        let message_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .submit_on_enter(true)
                .placeholder(language.copy().message_placeholder)
        });
        cx.subscribe_in(
            &message_input,
            window,
            |app, input, event, window, cx| match event {
                // Shift+Enter has already added a line.
                InputEvent::PressEnter { shift: false, .. } => app.send_chat(window, cx),
                InputEvent::Focus => app.release_push_to_talk(cx),
                InputEvent::Change => {
                    if let Some(chat) = &mut app.chat {
                        chat.text_changed(&input.read(cx).value());
                    }
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        let staff_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(language.copy().search_roles));
        cx.subscribe_in(&staff_search, window, |app, _, event, _, cx| {
            if matches!(event, InputEvent::Focus) {
                app.release_push_to_talk(cx);
            }
        })
        .detach();
        let search_input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&search_input, window, |app, _, event, _, cx| match event {
            InputEvent::PressEnter {
                secondary: false, ..
            } => app.submit_search(false, cx),
            InputEvent::Focus => app.release_push_to_talk(cx),
            InputEvent::Change => {
                app.search.invalidate();
                cx.notify();
            }
            _ => {}
        })
        .detach();
        Self::watch_activity(window, cx);
        let workspace_focus = cx.focus_handle();
        window.focus(&workspace_focus, cx);
        // Shortcuts need a focused element, also after the focused one disappears.
        cx.on_focus_lost(window, |app, window, cx| {
            if app.search.open {
                window.focus(&gpui::Focusable::focus_handle(&app.search_input, cx), cx);
            } else if app.roles.is_none()
                && let Some(form) = app.chat.as_ref().and_then(|chat| chat.poll_form.as_ref())
            {
                window.focus(&form.first_field(cx), cx);
            } else {
                window.focus(&app.workspace_focus, cx);
            }
        })
        .detach();
        Self {
            runtime,
            language,
            preferences,
            address,
            username,
            password,
            nickname,
            invitation,
            message_input,
            staff_search,
            search_input,
            search_focus: cx.focus_handle(),
            search: search::Search::default(),
            target_focus: cx.focus_handle(),
            target_pending: false,
            highlight_target: false,
            roles: None,
            staff_revision: 0,
            voice_actions_request: 0,
            workspace_focus,
            installation: None,
            admission: None,
            pending_admission: None,
            catalog_task: None,
            catalog_refresh: Arc::new(Notify::new()),
            event_task: None,
            events_connected: false,
            events_wake: Arc::new(Notify::new()),
            call: None,
            chat: None,
            inactive_chats: HashMap::new(),
            chat_task: None,
            chat_refresh: Arc::new(Notify::new()),
            upload_slots: Arc::new(Semaphore::new(MAX_UPLOADS)),
            downloads: HashMap::new(),
            previews: attachments::Previews::default(),
            unread: Unread::default(),
            report_task: None,
            verify_task: None,
            window_active: attention::is_in_use(window),
            missed: None,
            announced,
            titled: 0,
            placement_task: None,
            microphone_mode,
            global_key: None,
            channels_open: false,
            show_sign_in_form: false,
            switching_server: false,
            switching_channel: None,
            session_request_pending: false,
            error: None,
        }
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_address(self.address.read(cx).value().to_string(), window, cx);
    }

    fn open_last_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(address) = self.preferences.last_server().map(str::to_owned) else {
            return;
        };
        self.address.update(cx, |input, cx| {
            input.set_value(address.clone(), window, cx);
        });
        self.connect_address(address, window, cx);
    }

    fn connect_address(&mut self, address: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_request_pending {
            return;
        }
        self.session_request_pending = true;
        self.error = None;
        // Fresh admission can replace a saved credential. Keep the chooser open on restore errors.
        let result = self
            .runtime
            .spawn(async move { Server::open(&address).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                app.session_request_pending = false;
                match result {
                    Ok((server, installation, admission)) => {
                        app.preferences
                            .remember(server.origin(), installation.name.clone());
                        app.installation = Some((server, installation));
                        app.admission = admission;
                        app.open_default_text(cx);
                        app.refresh_catalog(cx);
                        app.watch_events(window, cx);
                    }
                    Err(error) => app.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_request_pending || !self.show_sign_in_form {
            return;
        }
        let Some((server, _)) = &self.installation else {
            return;
        };
        let server = server.clone();
        let username = self.username.read(cx).value().trim().to_string();
        let password = self.password.read(cx).value().to_string();
        self.password
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.session_request_pending = true;
        self.error = None;
        let result = self
            .runtime
            .spawn(async move { server.sign_in(username, password).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                app.session_request_pending = false;
                match result {
                    Ok(admission) => {
                        app.admission = Some(admission);
                        app.open_default_text(cx);
                        app.refresh_catalog(cx);
                        app.watch_events(window, cx);
                    }
                    Err(error) => app.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn sign_out(&mut self, scope: account::SignOut, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_request_pending || self.call.is_some() {
            return;
        }
        let Some(session) = self
            .admission
            .as_ref()
            .map(|admission| admission.session.clone())
        else {
            return;
        };
        self.session_request_pending = true;
        let result = self.runtime.spawn(async move {
            match scope {
                account::SignOut::ThisDevice => session.sign_out().await,
                account::SignOut::Everywhere => session.sign_out_everywhere().await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                app.session_request_pending = false;
                match result {
                    Ok(()) => app.clear_session(window, cx),
                    Err(error) => app.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn admit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((server, _)) = &self.installation else {
            return;
        };
        let server = server.clone();
        let nickname = self.nickname.read(cx).value().trim().to_owned();
        let invitation = self.invitation.read(cx).value().trim().to_owned();
        let pending = self.pending_admission.clone();
        self.session_request_pending = true;
        self.error = None;
        let result = self.runtime.spawn(async move {
            let pending = match pending {
                Some(pending) => pending,
                None => server.begin_admission(nickname, invitation).await?,
            };
            let admission = pending.finish().await;
            Ok::<_, Failure>((pending, admission))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or(Err(Failure::Network));
            let _ = this.update_in(cx, |app, window, cx| {
                app.session_request_pending = false;
                match result {
                    Ok((pending, admission)) => {
                        app.invitation
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        match admission {
                            Ok(admission) => {
                                app.pending_admission = None;
                                app.admission = Some(admission);
                                app.open_default_text(cx);
                                app.refresh_catalog(cx);
                                app.watch_events(window, cx);
                            }
                            Err(error) => {
                                app.pending_admission = Some(pending);
                                app.error = Some(error);
                            }
                        }
                    }
                    Err(error) => app.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn join_voice(
        &mut self,
        session: Session,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(call) = &mut self.call {
            if call.channel_id != id && !self.switching_server {
                self.switching_channel = Some((session, id, name));
                call.switch();
            }
            self.channels_open = false;
            cx.notify();
            return;
        }
        let (commands, receive) = mpsc::unbounded_channel();
        let (microphone_intent, desired_microphone) = watch::channel(None);
        let (send, mut events) = mpsc::unbounded_channel();
        self.error = None;
        self.channels_open = false;
        self.call = Some(Call {
            channel_id: id.clone(),
            name,
            commands,
            microphone_intent,
            connection: voice::ConnectionGeneration::default(),
            peers: Vec::new(),
            microphones: Vec::new(),
            outputs: Vec::new(),
            current_devices: voice::CurrentDevices::default(),
            deafened: false,
            state: CallState::Joining,
            can_publish: false,
            microphone_active: false,
            microphone_return: MicrophoneReturn::default(),
        });
        let settings = self.preferences.voice.clone();
        self.runtime.spawn(voice::run(
            session,
            id,
            settings,
            receive,
            desired_microphone,
            send,
        ));
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.recv().await {
                let ended = matches!(&event, Event::Ended(_));
                if this
                    .update_in(cx, |app, window, cx| {
                        app.on_call_event(event);
                        if ended && app.switching_server {
                            app.change_server(window, cx);
                        } else if ended
                            && let Some((session, id, name)) = app.switching_channel.take()
                        {
                            app.join_voice(session, id, name, window, cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                if ended {
                    return;
                }
            }
            let _ = this.update_in(cx, |app, window, cx| {
                app.microphone_mode.release_key();
                if app.call.take().is_some() {
                    app.error = Some(Failure::Voice);
                    cx.notify();
                }
                if app.switching_server {
                    app.change_server(window, cx);
                } else if let Some((session, id, name)) = app.switching_channel.take() {
                    app.join_voice(session, id, name, window, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn on_call_event(&mut self, event: Event) {
        let Some(call) = &mut self.call else {
            return;
        };
        match event {
            Event::Connected {
                connection,
                can_publish,
                peers,
            } => {
                call.connection = connection;
                if call.state == CallState::Joining
                    && can_publish
                    && self.preferences.microphone_on_join
                    && !self.microphone_mode.is_push_to_talk()
                {
                    call.set_microphone_intent(true);
                }
                if call.state == CallState::Reconnecting
                    && call.microphone_return.resumed(Instant::now())
                    && can_publish
                    && !call.deafened
                {
                    call.set_microphone_intent(true);
                }
                if call.state != CallState::Leaving {
                    call.state = CallState::Connected;
                }
                call.can_publish = can_publish;
                call.peers = peers;
            }
            Event::Peers(peers) => call.peers = peers,
            Event::Devices {
                microphones,
                outputs,
                current,
            } => {
                call.microphones = microphones;
                call.outputs = outputs;
                call.current_devices = current;
            }
            Event::CanPublish(allowed) => {
                call.can_publish = allowed;
                if !allowed {
                    call.set_microphone_intent(false);
                    self.microphone_mode.release_key();
                }
            }
            Event::MicrophoneActiveChanged(active) => {
                call.microphone_active = active;
                self.error = None;
            }
            Event::Reconnecting => {
                if call.state != CallState::Leaving {
                    call.state = CallState::Reconnecting;
                }
                call.microphone_active = false;
                let interrupted = self.microphone_mode == MicrophoneMode::Manual
                    && call.microphone_intent.borrow().is_some();
                call.set_microphone_intent(false);
                if interrupted {
                    call.microphone_return.interrupted(Instant::now());
                }
                self.microphone_mode.release_key();
            }
            Event::Replacing => {
                // A replacement session starts muted, like every new one.
                if call.state != CallState::Leaving {
                    call.state = CallState::Reconnecting;
                }
                call.microphone_active = false;
                call.set_microphone_intent(false);
                self.microphone_mode.release_key();
            }
            Event::Failed(error) => {
                if matches!(error, Failure::Microphone) {
                    call.set_microphone_intent(false);
                    self.microphone_mode.release_key();
                }
                self.error = Some(error);
            }
            Event::Ended(error) => {
                self.microphone_mode.release_key();
                self.call = None;
                self.error = error;
            }
        }
    }

    fn change_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(call) = &mut self.call {
            self.switching_server = true;
            self.switching_channel = None;
            call.leave();
            cx.notify();
            return;
        }
        self.switching_server = false;
        self.preferences.forget_last_server();
        self.installation = None;
        self.clear_session(window, cx);
        cx.notify();
    }

    fn clear_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = search::Search::default();
        self.target_pending = false;
        self.highlight_target = false;
        self.search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.admission = None;
        self.roles = None;
        self.pending_admission = None;
        self.catalog_task = None;
        self.event_task = None;
        self.events_connected = false;
        self.invitation
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.chat_task = None;
        self.chat = None;
        self.inactive_chats.clear();
        self.downloads.clear();
        self.previews.clear(cx);
        self.unread = Unread::default();
        self.missed = None;
        self.announced.withdraw_all(cx).detach();
        self.report_task = None;
        self.verify_task = None;
        self.message_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.channels_open = false;
        self.show_sign_in_form = false;
        self.error = None;
        cx.notify();
    }
}

impl Call {
    /// Turns the microphone on or off, which also cancels its pending return after a gap.
    fn set_microphone_intent(&mut self, enabled: bool) {
        self.microphone_return.cancel();
        self.microphone_intent
            .send_replace(enabled.then_some(self.connection));
    }

    fn leave(&mut self) {
        self.end(Command::Leave);
    }

    /// Ends this call so that the one in another channel can start right after it.
    fn switch(&mut self) {
        self.end(Command::Switch);
    }

    fn end(&mut self, command: Command) {
        self.state = CallState::Leaving;
        self.set_microphone_intent(false);
        let _ = self.commands.send(command);
    }
}
