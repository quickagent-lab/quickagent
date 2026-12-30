use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub struct HubDevice {
    pub server: String,
    pub name: String,
    pub id: String,
    pub token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HubShareMode {
    #[default]
    Observe,
    Control,
}

impl HubShareMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Control => "control",
        }
    }

    pub fn from_str(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("control") {
            Self::Control
        } else {
            Self::Observe
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct HubShareGuest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub can_control: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct HubShareSummary {
    pub share_id: String,
    pub room_id: String,
    pub host_id: String,
    pub host_name: String,
    pub title: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub mode: HubShareMode,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub guests: Vec<HubShareGuest>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct HubShareBlock {
    pub role: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub streaming: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct HubShareSnapshot {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub host_draft: String,
    #[serde(default)]
    pub blocks: Vec<HubShareBlock>,
}

#[derive(Clone, Deserialize)]
pub struct HubRoom {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub online: bool,
    pub members: usize,
    #[serde(default)]
    pub host: bool,
    pub project: Option<String>,
    #[serde(default)]
    pub agents: Vec<HubAgent>,
    #[serde(default)]
    pub peer_id: Option<String>,
    #[serde(default)]
    pub voice: Vec<String>,
    #[serde(default)]
    pub shares: Vec<HubShareSummary>,
}

#[derive(Clone, Deserialize)]
pub struct HubAgent {
    pub id: String,
    pub owner: String,
    pub account: String,
    pub name: String,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct HubMeeting {
    pub room_id: String,
    pub code: String,
    pub host: String,
    pub project: Option<String>,
    pub expires_at: i64,
}

#[derive(Clone, Deserialize)]
pub struct HubMail {
    pub seq: i64,
    pub from: String,
    pub room_id: String,
    pub sender: String,
    pub created_at: i64,
    pub kind: String,
    pub text: String,
    pub agent_id: Option<String>,
    pub agent_owner: Option<String>,
    pub agent_name: Option<String>,
}
impl HubMail {
    pub fn may_stage(&self, me: &str, room: &HubRoom) -> bool {
        self.room_id == room.id
            && match self.kind.as_str() {
                "task" => self.from != me,
                "mention" => {
                    self.agent_owner.as_deref() == Some(me)
                        && room.agents.iter().any(|a| {
                            a.owner == me && self.agent_id.as_deref() == Some(a.id.as_str())
                        })
                }
                _ => false,
            }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubDirectoryUser {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub last_seen: i64,
    /// "none" | "friend" | "outgoing" | "incoming"
    #[serde(default)]
    pub relation: String,
    #[serde(default)]
    pub room_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubFriendRequest {
    pub id: String,
    pub peer_id: String,
    pub peer_name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub online: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct HubDirectoryPage {
    #[serde(default)]
    pub users: Vec<HubDirectoryUser>,
    #[serde(default)]
    pub online_count: usize,
    #[serde(default)]
    pub query: String,
}

#[derive(Clone, Deserialize)]
pub struct HubPage {
    pub rooms: Vec<HubRoom>,
    pub invitations: Vec<HubMeeting>,
    pub active: Option<HubMeeting>,
    #[serde(default)]
    pub online_users: Vec<HubDirectoryUser>,
    #[serde(default)]
    pub friend_requests: Vec<HubFriendRequest>,
    #[serde(default)]
    pub outgoing_requests: Vec<HubFriendRequest>,
    #[serde(default)]
    pub me_avatar: String,
    #[serde(default)]
    pub avatars: std::collections::HashMap<String, String>,
    pub messages: Vec<HubMail>,
    pub cursor: i64,
    pub more: bool,
}

#[derive(Clone)]
pub enum HubReply {
    Session(HubDevice),
    Expired,
    Synced(HubPage),
    Created(HubMeeting),
    Preview(HubMeeting),
    Joined(String),
    Directory(HubDirectoryPage),
    FriendRequested {
        status: String,
        room_id: Option<String>,
    },
    FriendAccepted(String),
    AvatarUpdated(String),
    Done,
    Sent,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubAttachmentMeta {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub is_image: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubLiveFileMeta {
    pub offer_id: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubLiveTransferStatus {
    Waiting,
    Transferring,
    Verifying,
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct HubLiveTransfer {
    pub offer_id: String,
    pub name: String,
    pub size: u64,
    pub is_sender: bool,
    pub transferred: u64,
    pub bytes_per_sec: u64,
    pub status: HubLiveTransferStatus,
    pub saved_path: Option<std::path::PathBuf>,
    pub peer_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubPickerTab {
    #[default]
    Stickers,
    HermitCrab,
    Emoji,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubPanelTab {
    #[default]
    Contacts,
    Meetings,
    Inbox,
    Room,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubNotification {
    pub id: String,
    pub title: String,
    pub body: String,
    pub room_id: String,
    pub open_inbox: bool,
    pub control_request: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct HubMsgContextMenu {
    pub seq: i64,
    pub room_id: String,
    pub anchor: iced::Point,
}

#[derive(Clone)]
pub enum HubAction {
    Open,
    Close,
    TogglePanel,
    SetPanelTab(HubPanelTab),
    Server(String),
    Name(String),
    Password(String),
    InviteCode(String),
    Login,
    Register,
    Upgrade,
    Logout,
    ConfirmLogout,
    CancelLogout,
    Create,
    Copy(bool),
    Stop(String),
    Colleague(String),
    Invite(String),
    Code(String),
    Preview,
    Decide(HubMeeting, bool),
    Select(String),
    Project(String),
    SetProject,
    AgentName(String),
    SetAgent(bool),
    Mention(String),
    VoiceJoin,
    VoiceMute,
    VoiceLeave,
    VoiceEnded(u64, Result<(), String>),
    ShareStart {
        room_id: String,
        mode: HubShareMode,
    },
    ShareStop,
    ShareSetMode(HubShareMode),
    ShareGrantControl {
        guest_id: String,
        allowed: bool,
    },
    ShareDismissRequest(String),
    ShareJoin {
        room_id: String,
        share_id: String,
    },
    ShareLeave,
    ShareRequestControl,
    ShareGuestDraft(String),
    ShareGuestSend,
    ShareGuestStop,
    ShareObserveDraft(String),
    ShareObserveSend,
    SharePoll,
    NotifClick(String),
    NotifDismiss(String),
    OpenMsgMenu(i64),
    CloseMsgMenu,
    HandToAi(i64),
    SaveMsgToInbox(i64),
    CopyMsg(i64),
    InboxExecute {
        id: String,
        auto_send: bool,
    },
    InboxDismiss(String),
    InboxReply(String),
    InboxReload,
    PolicyColleagueInput(String),
    PolicySet {
        colleague: String,
        ai_auto: bool,
    },
    PolicyRemove(String),
    Quote,
    TogglePicker,
    SetPickerTab(HubPickerTab),
    SetEmojiCategory(usize),
    ClosePicker,
    ToggleAvatarPicker,
    CloseAvatarPicker,
    SelectPresetAvatar(String),
    PickCustomAvatar,
    UploadCustomAvatar(std::path::PathBuf),
    AvatarUploaded(Result<String, String>),
    AvatarFetched {
        account_id: String,
        version: String,
        result: Result<std::path::PathBuf, String>,
    },
    InsertEmoji(String),
    SendSticker {
        id: String,
        label: String,
    },
    PickImage,
    PickFile,
    SendLocalPath {
        room_id: String,
        path: std::path::PathBuf,
        force_image: bool,
    },
    AttachmentUploaded {
        room_id: String,
        result: Result<HubAttachmentMeta, String>,
    },
    FetchAttachment {
        id: String,
        name: String,
        open_after: bool,
    },
    AttachmentFetched {
        id: String,
        name: String,
        result: Result<std::path::PathBuf, String>,
        open_after: bool,
    },
    PreviewImage {
        title: String,
        path: std::path::PathBuf,
    },
    LiveFileOfferCreated {
        room_id: String,
        local_path: std::path::PathBuf,
        result: Result<HubLiveFileMeta, String>,
    },
    LiveFileAccept {
        offer_id: String,
        name: String,
        size: u64,
    },
    LiveFileStartReceive {
        offer_id: String,
        name: String,
        size: u64,
        dest_path: std::path::PathBuf,
    },
    LiveFileCancel(String),
    LiveFileOpenDir(std::path::PathBuf),
    LiveFilePoll,
    RoomFilter(String),
    OpenContactsTab,
    ContactSearchInput(String),
    ContactNoteInput(String),
    ContactSearch,
    ContactClearSearch,
    FriendRequestSend {
        target_id: String,
        name: String,
    },
    FriendRequestAccept(String),
    FriendRequestDecline(String),
    OpenDirectRoom(String),
    Draft(String, iced::widget::text_editor::Action),
    ToggleKind,
    Send(String),
    Stage(i64),
    Tick,
    Finished {
        serial: u64,
        op: &'static str,
        result: Result<HubReply, String>,
    },
}
// Message tracing must not include credentials, invitation codes or private messages.
impl std::fmt::Debug for HubAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HubAction")
    }
}
