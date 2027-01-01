use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub struct HubDevice {
    pub server: String,
    pub name: String,
    pub id: String,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct HubSavedProfile {
    pub server: String,
    pub name: String,
    #[serde(default)]
    pub password: String,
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

#[derive(Clone, Default, Deserialize)]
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
    pub is_private_drive: bool,
    #[serde(default)]
    pub my_role: String,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub invite_code: Option<String>,
    #[serde(default)]
    pub voice: Vec<String>,
    #[serde(default)]
    pub shares: Vec<HubShareSummary>,
}

impl HubRoom {
    /// True when this room is the user's personal singleton private cloud drive
    /// (works with both updated Hub servers exposing `is_private_drive` and older servers using `drv_` IDs).
    pub fn is_personal_drive(&self) -> bool {
        self.is_private_drive || (self.kind == "meeting" && self.members <= 1 && self.id.starts_with("drv_"))
    }

    pub fn is_group_chat(&self) -> bool {
        self.kind == "meeting" && !self.is_personal_drive()
    }

    pub fn is_owner(&self) -> bool {
        self.my_role == "owner" || (self.my_role.is_empty() && self.host)
    }

    pub fn is_admin(&self) -> bool {
        self.my_role == "admin"
    }

    pub fn can_manage_group(&self) -> bool {
        self.is_group_chat() && (self.is_owner() || self.is_admin())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubGroupMember {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub online: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubGroupDetails {
    pub room_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub my_role: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub expires_at: i64,
    #[serde(default)]
    pub members: Vec<HubGroupMember>,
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

#[derive(Clone, Deserialize, Serialize)]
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
    #[serde(default)]
    pub reply_to_seq: Option<i64>,
    #[serde(default)]
    pub recalled_at: Option<i64>,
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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HubRoomEvent {
    pub event_id: i64,
    pub room_id: String,
    pub kind: String,
    #[serde(default)]
    pub payload: serde_json::Value,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubStagedFile {
    pub path: std::path::PathBuf,
    pub name: String,
    pub size: u64,
    pub is_image: bool,
    pub is_video: bool,
    pub is_audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubPin {
    pub seq: i64,
    #[serde(default)]
    pub pinned_by: String,
    #[serde(default)]
    pub pinned_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubReaction {
    pub room_id: String,
    pub seq: i64,
    pub emoji: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub mine: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubRoomPref {
    #[serde(default)]
    pub read_seq: i64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubBlockedUser {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubForwardPreviewItem {
    pub sender: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubForwardCardMeta {
    pub bundle_id: String,
    pub title: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub preview: Vec<HubForwardPreviewItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubForwardBundleItem {
    #[serde(default)]
    pub sender_id: String,
    pub sender: String,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub created_at: i64,
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubForwardBundle {
    pub id: String,
    #[serde(default)]
    pub room_id: String,
    pub title: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub items: Vec<HubForwardBundleItem>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HubFavoriteItem {
    pub id: String,
    pub room_id: String,
    pub seq: i64,
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub payload: serde_json::Value,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubForwardMode {
    #[default]
    Individual,
    Merged,
}

#[derive(Debug, Clone, Default)]
pub struct HubForwardDraft {
    pub source_room_id: String,
    pub seqs: Vec<i64>,
    pub mode: HubForwardMode,
    pub selected_targets: Vec<String>,
    pub query: String,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubSearchTab {
    #[default]
    All,
    Images,
    Files,
    Links,
    Code,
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
    #[serde(default)]
    pub events: Vec<HubRoomEvent>,
    #[serde(default)]
    pub event_cursor: i64,
    #[serde(default)]
    pub pins: std::collections::HashMap<String, Vec<HubPin>>,
    #[serde(default)]
    pub reactions: Vec<HubReaction>,
    #[serde(default)]
    pub room_prefs: std::collections::HashMap<String, HubRoomPref>,
    #[serde(default)]
    pub blocked_users: Vec<HubBlockedUser>,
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
    Recalled {
        seq: i64,
        recalled_at: i64,
    },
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubVideoMeta {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub offer_id: String,
    pub name: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub thumb_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubAudioMeta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub peaks: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct HubVoiceMeta {
    pub id: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub peaks: Vec<u8>,
    #[serde(default)]
    pub transcript: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubDriveUploadPhase {
    Hashing,
    Uploading,
    Finalizing,
    Done,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct HubDriveUpload {
    pub id: String,
    pub room_id: String,
    pub parent_id: String,
    pub share_to_chat: bool,
    pub name: String,
    pub local_path: std::path::PathBuf,
    pub total_size: u64,
    pub transferred: u64,
    pub bytes_per_sec: u64,
    pub phase: HubDriveUploadPhase,
    pub created_at: i64,
    pub instant: bool,
    pub resumed: bool,
    pub attachment_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubDownloadPhase {
    Downloading,
    Paused,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct HubDownload {
    pub key: String,
    pub name: String,
    pub total_size: u64,
    pub downloaded: u64,
    pub bytes_per_sec: u64,
    pub resumed: bool,
    pub phase: HubDownloadPhase,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubDriveBreadcrumb {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubDriveNode {
    pub id: String,
    pub room_id: String,
    pub parent_id: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mime: String,
    pub sha256: String,
    pub uploader_id: String,
    pub uploader_name: String,
    pub created: i64,
    pub updated: i64,
    pub deleted_at: Option<i64>,
    pub can_modify: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HubDriveListing {
    pub room_id: String,
    pub breadcrumbs: Vec<HubDriveBreadcrumb>,
    pub nodes: Vec<HubDriveNode>,
    pub total_bytes: u64,
    pub file_count: u64,
    pub folder_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubDriveFilter {
    #[default]
    All,
    Folders,
    Docs,
    Images,
    Media,
    Trash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubRoomMenuConfirm {
    RemoveFriend,
    BlockUser,
    LeaveGroup,
    DissolveGroup,
}

#[derive(Clone)]
pub enum HubAction {
    Open,
    Close,
    TogglePanel,
    SetPanelTab(HubPanelTab),
    ToggleRoomMenu,
    CloseRoomMenu,
    ArmRoomMenuConfirm(Option<HubRoomMenuConfirm>),
    Server(String),
    Name(String),
    Password(String),
    InviteCode(String),
    ToggleRememberLogin,
    SelectSavedProfile(usize),
    RemoveSavedProfile(usize),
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
    CopyImageToClipboard(i64),
    SaveAttachmentAs(i64),
    SaveAttachmentResolved {
        source: std::path::PathBuf,
        dest: std::path::PathBuf,
    },
    SetReplyTo(Option<i64>),
    JumpToMsg(i64),
    RecallMsg(i64),
    ReEditRecalled(i64),
    DeleteMsgLocal(i64),
    PasteClipboard,
    PasteResolved {
        files: Vec<String>,
        fallback_text: Option<String>,
    },
    StageLocalPaths(Vec<String>),
    RemoveStagedFile(usize),
    ClearStagedFiles,
    SendStagedFiles,
    Toast(String, bool),
    // Phase 2: multi-select, forwarding, pins, reactions, zoom/translate, search, favorites, reminders, friend/block governance
    EnterMultiSelect(i64),
    ToggleSelectMsg(i64),
    ExitMultiSelect,
    MultiSelectDelete,
    MultiSelectFavorite,
    MultiSelectHandToAi,
    OpenForwardPicker {
        seqs: Vec<i64>,
        mode: HubForwardMode,
    },
    CloseForwardPicker,
    ForwardSetMode(HubForwardMode),
    ForwardToggleTarget(String),
    ForwardSearch(String),
    ForwardNote(String),
    SubmitForward,
    OpenForwardBundle(String),
    ForwardBundleLoaded(Result<HubForwardBundle, String>),
    CloseForwardReader,
    TogglePinMsg(i64),
    ToggleReaction {
        seq: i64,
        emoji: String,
    },
    OpenZoomReader(i64),
    CloseZoomReader,
    ZoomFontDelta(f32),
    TranslateMsg(i64),
    TranslateResolved {
        seq: i64,
        result: Result<String, String>,
    },
    HideTranslation(i64),
    OpenSearch,
    CloseSearch,
    SearchQuery(String),
    SearchTab(HubSearchTab),
    OpenFavorites,
    CloseFavorites,
    FavoritesLoaded(Result<Vec<HubFavoriteItem>, String>),
    AddFavorite(i64),
    RemoveFavorite(String),
    FavoritesTab(String),
    OpenReminderPicker(i64),
    CloseReminderPicker,
    CreateReminder {
        seq: i64,
        minutes: i64,
        label: String,
    },
    DismissReminder(String),
    RemoveFriend {
        peer_id: String,
        name: String,
    },
    BlockUser {
        target_id: String,
        name: String,
    },
    UnblockUser(String),
    ToggleRoomPin(String),
    ToggleRoomMute(String),
    // Phase 3: screen capture, image annotation & offscreen 2x DPI chat long-screenshot
    StartScreenCapture,
    EditImageMsg(i64),
    ScreenCaptured(Result<(u32, u32, Vec<u8>), String>),
    ShotSetTool(u8),
    ShotSetColor([u8; 4]),
    ShotPointerDown(f32, f32),
    ShotPointerMove(f32, f32),
    ShotPointerUp(f32, f32),
    ShotUndo,
    ShotResetCrop,
    ShotExport(u8),
    ShotClose,
    GenerateLongShot(Vec<i64>),
    LongShotReady(Result<(std::path::PathBuf, u32, u32, Vec<u8>), String>),
    LongShotTogglePrivacy,
    LongShotToggleWatermark,
    LongShotExport(u8),
    LongShotClose,
    // Phase 4: qa-media-player, video/audio messages & real-time voice recording
    StartVoiceRecord,
    CancelVoiceRecord,
    FinishVoiceRecord,
    VoiceUploaded {
        room_id: String,
        duration_ms: u64,
        peaks: Vec<u8>,
        result: Result<HubAttachmentMeta, String>,
    },
    VideoUploaded {
        room_id: String,
        name: String,
        size: u64,
        duration_ms: u64,
        width: u32,
        height: u32,
        thumb_id: String,
        local_path: std::path::PathBuf,
        drive_upload_id: Option<String>,
        result: Result<HubAttachmentMeta, String>,
    },
    AudioUploaded {
        room_id: String,
        name: String,
        size: u64,
        duration_ms: u64,
        peaks: Vec<u8>,
        local_path: std::path::PathBuf,
        drive_upload_id: Option<String>,
        result: Result<HubAttachmentMeta, String>,
    },
    ToggleVoicePlay(i64),
    TranscribeVoice(i64),
    OpenMediaPlayer {
        seq: i64,
        title: String,
        is_video: bool,
    },
    CloseMediaPlayer,
    MediaPlayerToggle,
    MediaPlayerSeek(u64),
    MediaPlayerSpeed(f32),
    MediaPlayerVolume(f32),
    MediaPlayerToggleMute,
    MediaPlayerToggleLoop,
    MediaPlayerOpenExternal,
    MediaPlayerSaveAs,
    FileDragHover(bool),
    // Phase 5: Room Drive (group shared drive + 1-person private drive + chunked upload + local folder sync)
    CreatePrivateDrive,
    OpenRoomDrive,
    CloseRoomDrive,
    DriveRefresh,
    DriveNavigate(String),
    DriveSearch(String),
    DriveSetFilter(HubDriveFilter),
    DriveNewFolderInput(String),
    DriveCreateFolder,
    DriveStartRename(String, String),
    DriveRenameInput(String),
    DriveSubmitRename,
    DriveCancelRename,
    DriveDelete {
        node_id: String,
        permanent: bool,
    },
    DriveRestore(String),
    DrivePickUpload,
    DriveUploadPaths(Vec<std::path::PathBuf>),
    DriveUploadDone {
        upload_id: String,
        room_id: String,
        name: String,
        result: Result<String, String>,
    },
    DriveDownload {
        node_id: String,
        name: String,
        open_after: bool,
    },
    PauseDriveDownload(String),
    DriveDownloadDone {
        node_id: String,
        name: String,
        open_after: bool,
        result: Result<Option<std::path::PathBuf>, String>,
    },
    DriveShareToChat(String),
    DriveSaveAttachment(i64),
    DriveListingLoaded {
        serial: u64,
        result: Result<HubDriveListing, String>,
    },
    DriveOpDone(Result<String, String>),
    DrivePrivateRoomCreated(Result<(String, String, bool), String>),
    DriveChatFileUploaded {
        upload_id: String,
        room_id: String,
        name: String,
        local_path: std::path::PathBuf,
        result: Result<(String, String, bool), String>,
    },
    DriveUploadPoll,
    DriveUploadCancel(String),
    DriveUploadRetry(String),
    DriveToggleSyncSettings,
    DriveSyncToggleKind(u8),
    DriveSyncPickFolder,
    DriveSyncFolderPicked(std::path::PathBuf),
    DriveSyncRemoveFolder(usize),
    DriveSyncExtsInput(String),
    DriveSyncExcludesInput(String),
    DriveSyncRunNow,
    DriveSyncFinished(Result<String, String>),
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
        local_path: std::path::PathBuf,
        drive_upload_id: Option<String>,
        result: Result<HubAttachmentMeta, String>,
    },
    FetchAttachment {
        id: String,
        name: String,
        open_after: bool,
    },
    PauseAttachmentDownload(String),
    DownloadPoll,
    OpenAttachmentExternal(i64),
    RevealAttachmentInOs(i64),
    AttachmentFetched {
        id: String,
        name: String,
        result: Result<Option<std::path::PathBuf>, String>,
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
    // Group chat management (create / members / roles / transfer / kick / leave / dissolve)
    GroupCreateNameInput(String),
    GroupCreateSubmit,
    GroupLoadMembers(String),
    GroupMembersLoaded {
        room_id: String,
        result: Result<HubGroupDetails, String>,
    },
    GroupInviteMemberInput(String),
    GroupInviteMemberSubmit(String),
    GroupRefreshCode(String),
    GroupCopyCode(String),
    GroupSetAdmin {
        room_id: String,
        target_id: String,
        is_admin: bool,
    },
    GroupTransferOwner {
        room_id: String,
        target_id: String,
    },
    GroupKick {
        room_id: String,
        target_id: String,
    },
    GroupLeave(String),
    GroupDissolve(String),
    GroupConfirmAction(Option<String>),
    GroupOpDone {
        room_id: String,
        notice: String,
        close_room: bool,
        select_room: bool,
        result: Result<Option<String>, String>,
    },
    Draft(String, iced::widget::text_editor::Action),
    ToggleKind,
    Send(String),
    Stage(i64),
    // NES console floating Hub mini-app & game netplay invite cards
    NesOverlayToggle,
    NesOverlayClose,
    NesOverlayDraft(String),
    NesOverlayNote(String),
    NesOverlaySend,
    NesOverlayToggleStickers,
    NesOverlayStickerPack(usize),
    NesOverlaySendInvite,
    NesOverlayCaptureScreenshot,
    NesInviteCoverUploaded {
        room_id: String,
        invite_json: String,
        local_path: std::path::PathBuf,
        result: Result<HubAttachmentMeta, String>,
    },
    NesJoinInvite {
        addr: String,
        pin: String,
        title: String,
        spectate: bool,
    },
    Tick,
    AvTick,
    RemoteTick,
    RemoteCommands(Vec<serde_json::Value>),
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
