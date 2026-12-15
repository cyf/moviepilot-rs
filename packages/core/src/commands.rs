use crate::callbacks::{CallbackConfig, CallbackReceiptPage, CallbackStatus, CallbackToken};
use crate::downloads::connections::{
    DownloadDestination, DownloaderConfig, DownloaderConnections, DownloaderInstance,
};
use crate::downloads::settings::*;
use crate::downloads::source::*;
use crate::episode_groups::{EpisodeGroupDetails, EpisodeGroupSummary};
use crate::intake::*;
use crate::media_server::connections::{MediaServerConfig, MediaServerInstance};
use crate::media_server::music::{
    MusicServerAlbumStatusPage, MusicServerAlbumStatusRequest, MusicServerPresence,
    MusicServerRecordingPresence, MusicServerRecordingStatusPage,
    MusicServerRecordingStatusRequest,
};
use crate::messaging::{
    TelegramConfig, TelegramConnectionTest, TelegramHistoryPage, TelegramStatus,
};
use crate::music::{
    acquisition::{
        MusicAcquisitionPage, MusicAcquisitionTarget, MusicAudioPolicy, MusicResourceRequest,
        MusicResourceSearch,
    },
    coverage::MusicAlbumCoverage,
    download::MusicDownloadSource,
    library::{MusicLibraryGroupPage, MusicLibraryPage},
    organization::{MusicOrganizationPage, MusicOrganizationPlan},
    processing::{
        MusicProcessingPage, MusicProcessingPolicy, MusicProcessingSettings, MusicProcessingTask,
    },
    recognition::{
        MusicBatchRecognitionPage, MusicBatchRecognitionRun, MusicCueTrackBinding,
        MusicFileBinding, MusicRecognitionCachePage, MusicRecognitionCandidates,
        MusicRecognitionReview, MusicRecognitionState,
    },
    recording_acquisition::{
        MusicRecordingAcquisitionPage, MusicRecordingAcquisitionTarget,
        MusicRecordingResourceSearch,
    },
    recording_subscriptions::{
        MusicRecordingSubscription, MusicRecordingSubscriptionHistoryPage,
        MusicRecordingSubscriptionProgress, MusicRecordingSubscriptionRequest,
        MusicRecordingSubscriptionRunPage,
    },
    subscriptions::{
        MusicSubscription, MusicSubscriptionHistoryPage, MusicSubscriptionHistoryRequest,
        MusicSubscriptionProgress, MusicSubscriptionRequest, MusicSubscriptionRunPage,
    },
    tagging::{
        MusicTagPolicy, MusicTaggingCoverSource, MusicTaggingDestinationPage, MusicTaggingPage,
        MusicTaggingPlan,
    },
    MusicAlbumDetails, MusicAlbumType, MusicArtistAlbumPage, MusicArtistDetails,
    MusicArtistSubscriptionRequest, MusicArtistSubscriptionResult, MusicExplorePage,
    MusicExploreRequest, MusicLyricsBatchResult, MusicLyricsLookup, MusicLyricsPolicy,
    MusicLyricsQuery, MusicLyricsScrapeRequest, MusicLyricsScrapeResult, MusicRecording,
    MusicRecordingPage, MusicRecordingReleasePage, MusicReleasePage, MusicSearchPage,
};
use crate::plugins::{
    PluginApiInvoke, PluginDashboardMeta, PluginSidebarEntry, PluginUiSnapshot, PluginUiUpdate,
    PluginUiView,
};
use crate::subscriptions::share::{SubscriptionImportPreview, SubscriptionImportResult};
use crate::subscriptions::{activity::SubscriptionActivityPage, files::SubscriptionFiles};
use crate::subtitles::{LibrarySubtitleSource, SubtitleDownload, SubtitleResult};
use crate::workflows::{WorkflowImportPreview, WorkflowImportResult};
use crate::{
    agent::{AgentSession, AgentSessionPage, ModelConfig, ModelProvider, ModelTest},
    backups::{
        BackupPage, BackupPolicy, BackupState, BackupVerification, ProfileImportPreview,
        ProfileImportResult,
    },
    classification::analysis::{
        ClassificationImpact, ClassificationImpactRequest, LibraryClassificationPlan,
        LibraryClassificationRequest, LibraryClassificationResult,
    },
    library::matching::{
        LibraryMatchPlan, LibraryMatchRequest, LibraryMatchResult, LibraryMatchSelection,
    },
    library::nfo::{NfoImportPlan, NfoImportResult},
    library::remote::{RemoteLibraryFile, RemoteLibraryInventory},
    mcp::clients::{McpClient, McpClientConfig, McpClientCredentials, McpClientTool},
    mcp::{McpConfig, McpState, McpTestResult},
    scrape::batch::{ScrapeBatch, ScrapeBatchRequest},
    sites::cookiecloud::{
        CookieCloudConfig, CookieCloudCredentials, CookieCloudResult, CookieCloudReview,
        CookieCloudState,
    },
    sites::rss::{SiteRssOptions, SiteRssResult, SiteRssReview},
    sites::statistics::{SiteStatistics, SiteStatisticsPolicy},
    storage_browser::{
        is_remote_root, AliPanAuthorization, AliPanAuthorizationStatus, StorageCatalogEntry,
        StorageConnection, StorageConnectionConfig, StorageConnectionCredentials,
        StorageCreateDirectoryRequest, StorageDeleteRequest, StorageDeleteReview,
        StorageExportChunk, StorageExportChunkRequest, StorageExportManifest, StorageFileDownload,
        StorageFileDownloadRequest, StorageImagePreview, StorageImagePreviewRequest,
        StorageListRequest, StorageOption, StoragePage, StorageRemoteFileDownloadRequest,
        StorageRemoteListRequest, StorageRenameRequest, StorageRoot, StorageTransferRequest,
        StorageTransferReview, StorageUsage,
    },
    tools::{ServiceTool, ServiceToolCall},
    workflows::{StorageOrganizationRequest, StorageOrganizationReview, StorageOrganizationSource},
};
use crate::{models::*, AppError, Engine, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};
use ts_rs::TS;

/// Typed desktop command boundary. TypeScript is generated from these Rust types.
#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "args", rename_all = "snake_case")]
pub enum CommandRequest {
    StorageRoots,
    StorageOptions,
    StorageCatalog,
    StorageUsage,
    StorageConnections,
    SaveStorageConnection {
        config: StorageConnectionConfig,
        credentials: Option<StorageConnectionCredentials>,
    },
    DeleteStorageConnection {
        id: String,
        revision: String,
    },
    TestStorageConnection {
        id: String,
    },
    BeginAlipanAuthorization {
        connection_id: String,
    },
    PollAlipanAuthorization {
        connection_id: String,
    },
    BeginU115Authorization {
        connection_id: String,
    },
    BeginU115BrowserAuthorization {
        connection_id: String,
        broker_url: String,
    },
    PollU115Authorization {
        connection_id: String,
    },
    StorageRemoteList {
        request: StorageRemoteListRequest,
    },
    DownloadStorageRemoteFile {
        request: StorageRemoteFileDownloadRequest,
    },
    StorageList {
        request: StorageListRequest,
    },
    PreviewStorageImage {
        request: StorageImagePreviewRequest,
    },
    DownloadStorageFile {
        request: StorageFileDownloadRequest,
    },
    StartStorageFileExport {
        request: StorageFileDownloadRequest,
    },
    StartStorageRemoteFileExport {
        request: StorageRemoteFileDownloadRequest,
    },
    StorageExportManifest {
        job_id: String,
    },
    ReadStorageExportChunk {
        request: StorageExportChunkRequest,
    },
    DiscardStorageExport {
        job_id: String,
    },
    CreateStorageDirectory {
        request: StorageCreateDirectoryRequest,
    },
    RenameStorageEntry {
        request: StorageRenameRequest,
    },
    PreviewStorageDelete {
        request: StorageListRequest,
    },
    PreviewStorageTransfer {
        request: StorageTransferRequest,
    },
    ExecuteStorageTransfer {
        review: StorageTransferReview,
        confirmed: bool,
    },
    ReviewStorageOrganization {
        request: StorageOrganizationRequest,
    },
    RecommendStorageEpisodePattern {
        sources: Vec<StorageOrganizationSource>,
    },
    ExecuteStorageOrganization {
        review_id: String,
        confirmed: bool,
    },
    DeleteStorageEntry {
        request: StorageDeleteRequest,
    },
    IntakeSources,
    SaveIntakeSource {
        source: IntakeSource,
    },
    DeleteIntakeSource {
        id: String,
        revision: String,
    },
    StartIntakeScan {
        request: IntakeScanRequest,
    },
    IntakeEntries {
        request: IntakePageRequest,
    },
    IntakeEntry {
        id: String,
    },
    PreviewIntakeMatch {
        request: IntakeMatchRequest,
    },
    PreviewIntakeOrganization {
        request: IntakeOrganizationRequest,
    },
    ExecuteIntakeEntry {
        request: IntakeExecuteRequest,
    },
    RetryIntakeEntry {
        request: IntakeRevisionRequest,
    },
    SkipIntakeEntry {
        request: IntakeRevisionRequest,
    },
    MusicProcessingPolicy,
    SaveMusicProcessingPolicy {
        policy: MusicProcessingPolicy,
        expected_revision: String,
    },
    MusicProcessingTasks {
        page: u32,
    },
    MusicProcessingTask {
        task_id: String,
    },
    RetryMusicProcessing {
        task_id: String,
        expected_revision: String,
        confirmed: bool,
        rebuild: bool,
    },
    SkipMusicProcessing {
        task_id: String,
        expected_revision: String,
    },
    RunMusicProcessing,
    MusicServerPresence {
        target_id: String,
    },
    MusicServerAlbumStatus {
        request: MusicServerAlbumStatusRequest,
    },
    MusicServerRecordingPresence {
        target_id: String,
    },
    MusicServerRecordingStatus {
        request: MusicServerRecordingStatusRequest,
    },
    MusicRecordingSubscriptions,
    SaveMusicRecordingSubscription {
        request: MusicRecordingSubscriptionRequest,
    },
    DeleteMusicRecordingSubscription {
        id: String,
        expected_revision: String,
    },
    StartMusicRecordingSubscriptionSearch {
        id: String,
    },
    MusicRecordingSubscriptionProgress {
        id: String,
    },
    MusicRecordingSubscriptionProgresses,
    MusicRecordingSubscriptionRuns {
        id: Option<String>,
        page: u32,
    },
    RunMusicRecordingSubscriptions,
    ReconcileMusicRecordingSubscriptionCompletions,
    MusicRecordingSubscriptionHistory {
        request: MusicSubscriptionHistoryRequest,
    },
    RestoreMusicRecordingSubscriptionHistory {
        id: String,
        expected_revision: String,
        confirmed: bool,
    },
    DeleteMusicRecordingSubscriptionHistory {
        id: String,
        expected_revision: String,
        confirmed: bool,
    },
    MusicSubscriptions,
    SaveMusicSubscription {
        request: MusicSubscriptionRequest,
    },
    DeleteMusicSubscription {
        id: String,
        expected_revision: String,
    },
    StartMusicSubscriptionSearch {
        id: String,
    },
    MusicSubscriptionProgress,
    MusicSubscriptionRuns {
        subscription_id: Option<String>,
        page: u32,
    },
    RunMusicSubscriptions,
    MusicSubscriptionHistory {
        request: MusicSubscriptionHistoryRequest,
    },
    ReconcileMusicSubscriptionCompletions,
    RestoreMusicSubscriptionHistory {
        id: String,
        expected_revision: String,
        confirmed: bool,
    },
    DeleteMusicSubscriptionHistory {
        id: String,
        expected_revision: String,
        confirmed: bool,
    },
    MusicAcquisitionTarget {
        album_id: String,
        release_id: String,
    },
    MusicRecordingAcquisitionTarget {
        recording_id: String,
    },
    SearchRecordingResources {
        target_id: String,
        query: Option<String>,
        policy: Option<MusicAudioPolicy>,
    },
    SubmitRecordingResource(MusicResourceRequest),
    MusicRecordingAcquisitions {
        page: u32,
    },
    SearchMusicResources {
        target_id: String,
        query: Option<String>,
        policy: Option<MusicAudioPolicy>,
    },
    SubmitMusicResource(MusicResourceRequest),
    MusicAcquisitions {
        page: u32,
    },
    MusicAlbumCoverage {
        target_id: String,
    },
    MusicDownloadSource {
        task_id: String,
    },
    ScanMusicDownload {
        task_id: String,
    },
    MusicTaggingDestinations {
        page: u32,
    },
    MusicTaggingPlans {
        page: u32,
    },
    MusicTaggingPlan {
        plan_id: String,
    },
    PreviewMusicTagging {
        destination_ids: Vec<String>,
        #[serde(default)]
        text_policy: MusicTagPolicy,
        #[serde(default)]
        cover_policy: MusicTagPolicy,
        #[serde(default)]
        cover_source: MusicTaggingCoverSource,
        cover_path: Option<String>,
    },
    ExecuteMusicTagging {
        plan_id: String,
        revision: String,
        confirmed: bool,
    },
    DiscardMusicTagging {
        plan_id: String,
        revision: String,
        confirmed: bool,
    },
    MusicOrganizationPlans {
        page: u32,
    },
    MusicOrganizationPlan {
        id: String,
    },
    PreviewMusicOrganization {
        file_ids: Vec<String>,
        destination: String,
        template: String,
        include_companions: bool,
    },
    ExecuteMusicOrganization {
        plan_id: String,
        confirmed: bool,
    },
    DiscardMusicOrganization {
        plan_id: String,
        revision: String,
        confirmed: bool,
    },
    MusicRecognition {
        file_id: String,
    },
    RecognizeMusicBatch {
        file_ids: Vec<String>,
    },
    MusicBatchRecognition {
        id: String,
    },
    MusicBatchRecognitions {
        page: u32,
    },
    MusicRecognitionCandidates {
        file_id: String,
        query: Option<String>,
        page: u32,
        #[ts(optional = nullable)]
        fingerprint: Option<bool>,
    },
    PreviewMusicRecognition {
        file_id: String,
        album_id: String,
        release_id: String,
        track_id: String,
    },
    PreviewMusicCueRecognition {
        file_id: String,
        cue_track_number: u32,
        album_id: String,
        release_id: String,
        track_id: String,
    },
    ConfirmMusicRecognition {
        review_id: String,
        confirmed: bool,
        correction: bool,
    },
    ConfirmMusicCueTrackRecognition {
        review_id: String,
        confirmed: bool,
        correction: bool,
    },
    DeleteMusicRecognition {
        file_id: String,
        revision: String,
        confirmed: bool,
    },
    DeleteMusicCueTrackRecognition {
        file_id: String,
        cue_track_number: u32,
        revision: String,
        confirmed: bool,
    },
    DiscardMusicRecognition {
        review_id: String,
    },
    MusicRecognitionCache,
    DeleteMusicRecognitionCache {
        key: String,
    },
    ClearMusicRecognitionCache,
    MusicLibrary {
        page: u32,
    },
    MusicLibraryGroups {
        page: u32,
    },
    ScanMusicLibrary {
        root: String,
    },
    SetMusicLibraryWatching {
        enabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        recognize: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        organize: Option<bool>,
    },
    MusicSearch {
        query: String,
        page: u32,
    },
    LookupMusicLyrics {
        query: MusicLyricsQuery,
    },
    ScrapeMusicLyrics {
        request: MusicLyricsScrapeRequest,
    },
    ScrapeMusicLibraryLyricsBatch {
        file_ids: Vec<String>,
        policy: MusicLyricsPolicy,
    },
    MusicExplore {
        #[serde(flatten)]
        request: MusicExploreRequest,
    },
    MusicRecordings {
        query: String,
        page: u32,
    },
    MusicRecording {
        id: String,
    },
    MusicRecordingReleases {
        id: String,
        page: u32,
    },
    MusicAlbum {
        id: String,
    },
    MusicArtist {
        id: String,
    },
    MusicAlbumEdition {
        id: String,
        release_id: String,
    },
    MusicAlbumReleases {
        id: String,
        page: u32,
    },
    MusicArtistAlbums {
        id: String,
        page: u32,
        album_type: Option<MusicAlbumType>,
    },
    SaveMusicArtistSubscriptions {
        request: MusicArtistSubscriptionRequest,
    },
    ExportSubscriptions,
    PreviewSubscriptionImport {
        payload: String,
    },
    ImportSubscriptions {
        payload: String,
    },
    SiteStatistics {
        site_id: Option<String>,
    },
    StartSiteStatistics {
        site_ids: Vec<String>,
    },
    SiteStatisticsPolicy,
    SaveSiteStatisticsPolicy {
        policy: SiteStatisticsPolicy,
    },
    SourceDirectories {
        downloader_id: Option<String>,
    },
    SaveSourceDirectories {
        downloader_id: Option<String>,
        policy: SourceDirectoryPolicy,
    },
    PreviewSourceOrganization {
        request: SourceOrganizationRequest,
    },
    TorrentSettings {
        hash: String,
        downloader_id: Option<String>,
    },
    PreviewTorrentSettings {
        hash: String,
        downloader_id: Option<String>,
        revision: String,
        patch: TorrentSettingsPatch,
    },
    ConfirmTorrentSettings {
        review_id: String,
        confirmed_move: bool,
    },
    DiscardTorrentSettings {
        review_id: String,
    },
    TorrentSettingsHistory {
        page: u32,
    },
    CheckTorrentSettings {
        id: String,
    },
    TorrentContent {
        hash: String,
        #[serde(default)]
        downloader_id: Option<String>,
    },
    SetTorrentContent {
        hash: String,
        revision: String,
        wanted: Vec<u32>,
        confirmed: bool,
        #[serde(default)]
        downloader_id: Option<String>,
    },
    MediaServerConnections,
    SaveMediaServerConnection {
        config: MediaServerConfig,
        token: Option<String>,
    },
    DeleteMediaServerConnection {
        id: String,
        revision: String,
    },
    TestMediaServerConnection {
        id: String,
    },
    MediaServerLibraries {
        id: String,
    },
    ServerLibraryStatusOn {
        server_id: Option<String>,
    },
    SyncServerLibraryOn {
        server_id: Option<String>,
    },
    RefreshServerLibraryOn {
        server_id: String,
        #[serde(default)]
        #[ts(optional = nullable)]
        library_id: Option<String>,
    },
    ServerMediaAvailability {
        request: ServerMediaAvailabilityRequest,
    },
    ServerMediaPlaybackLink {
        request: ServerMediaPlaybackRequest,
    },
    ServerMediaArtwork {
        request: ServerMediaArtworkRequest,
    },
    ServerContinueWatching {
        request: ServerPlaybackRequest,
    },
    ServerRecentlyAdded {
        request: ServerPlaybackRequest,
    },
    ServerPlaybackForUser {
        request: ServerPlaybackRequest,
        username: String,
        latest: bool,
    },
    ServerMediaCounts {
        server_id: Option<String>,
    },
    DownloadDestination {
        release_id: String,
        downloader_id: Option<String>,
        download_directory: Option<String>,
    },
    SubmitReviewed {
        release_id: String,
        media: Option<Media>,
        download_directory: Option<String>,
        category_id: Option<String>,
        downloader_id: Option<String>,
        destination_fingerprint: String,
    },
    DownloaderConnections,
    SaveDownloaderConnection {
        config: DownloaderConfig,
        password: Option<String>,
    },
    DeleteDownloaderConnection {
        id: String,
        revision: String,
    },
    SetDefaultDownloader {
        id: Option<String>,
    },
    TestDownloaderConnection {
        id: String,
    },
    DownloadsOn {
        downloader_id: Option<String>,
    },
    ControlDownloadOn {
        hash: String,
        #[ts(type = "\"pause\" | \"resume\" | \"recheck\"")]
        action: String,
        downloader_id: Option<String>,
    },
    BatchControlDownloads {
        hashes: Vec<String>,
        #[ts(type = "\"pause\" | \"resume\" | \"recheck\"")]
        action: String,
        downloader_id: Option<String>,
    },
    ControlDownloadQueue {
        hash: String,
        action: DownloadQueueAction,
        downloader_id: Option<String>,
    },
    PreviewDownloadRemovalOn {
        hash: String,
        downloader_id: Option<String>,
    },
    PreviewOrganizationOn {
        hash: String,
        media: Media,
        downloader_id: Option<String>,
        minimum_size_mib: Option<u32>,
    },
    SubmitOn {
        release_id: String,
        media: Option<Media>,
        download_directory: Option<String>,
        category_id: Option<String>,
        downloader_id: Option<String>,
    },
    DatabaseBackupState,
    SaveDatabaseBackupPolicy {
        policy: BackupPolicy,
        revision: String,
    },
    DatabaseBackups {
        page: u32,
    },
    StartDatabaseBackup,
    VerifyDatabaseBackup {
        name: String,
    },
    DeleteDatabaseBackup {
        name: String,
        confirmed: bool,
    },
    ExportProfile,
    PreviewProfileImport {
        payload: String,
    },
    ImportProfile {
        payload: String,
        revision: String,
        confirmed: bool,
    },
    SearchSubtitles {
        query: String,
        language: Option<String>,
        page: u32,
    },
    DownloadSubtitle {
        #[ts(type = "number")]
        file_id: u64,
    },
    SaveLibrarySubtitle {
        item_id: String,
        source: LibrarySubtitleSource,
        language: Option<String>,
    },
    SaveRemoteLibrarySubtitle {
        file: StorageFileDownloadRequest,
        source: LibrarySubtitleSource,
        language: Option<String>,
    },
    SearchSiteSubtitles {
        site_id: String,
        revision: String,
        query: String,
        page: u32,
    },
    DownloadSiteSubtitle {
        site_id: String,
        revision: String,
        #[ts(type = "number")]
        file_id: u64,
        file_name: String,
    },
    ReleaseSubtitles {
        release_id: String,
    },
    DownloadReleaseSubtitle {
        release_id: String,
        #[ts(type = "number")]
        file_id: u64,
    },
    StartSiteRss {
        site_id: String,
    },
    SiteRssReview {
        job_id: String,
    },
    SaveSiteRss {
        preview_id: String,
        options: SiteRssOptions,
    },
    DiscardSiteRss {
        preview_id: String,
    },
    Cookiecloud,
    SaveCookiecloud {
        config: CookieCloudConfig,
        credentials: Option<CookieCloudCredentials>,
    },
    StartCookiecloudPreview,
    CookiecloudReview {
        job_id: String,
    },
    ApplyCookiecloudPreview {
        preview_id: String,
        site_ids: Vec<String>,
    },
    DiscardCookiecloudPreview {
        preview_id: String,
    },
    McpClients,
    SaveMcpClient {
        config: McpClientConfig,
        credentials: Option<McpClientCredentials>,
    },
    DeleteMcpClient {
        id: String,
        revision: String,
    },
    DiscoverMcpClient {
        id: String,
        revision: String,
    },
    McpClientTools,
    ModelProviders,
    SaveModelProvider {
        config: ModelConfig,
        credential: Option<String>,
    },
    DeleteModelProvider {
        id: String,
        revision: String,
    },
    ModelCatalog {
        id: String,
    },
    TestModelProvider {
        id: String,
    },
    AgentSessions {
        page: u32,
    },
    AgentSession {
        id: String,
    },
    SetAgentProvider {
        id: String,
        revision: String,
        provider_id: String,
    },
    CreateAgentSession {
        provider_id: String,
        title: String,
        tools: Vec<String>,
    },
    RenameAgentSession {
        id: String,
        revision: String,
        title: String,
    },
    DeleteAgentSession {
        id: String,
        revision: String,
    },
    SendAgentMessage {
        id: String,
        revision: String,
        prompt: String,
    },
    TranscribeAgentAudio {
        provider_id: String,
        audio: String,
        model: Option<String>,
        language: Option<String>,
    },
    SpeakAgentMessage {
        session_id: String,
        message_id: String,
        model: Option<String>,
        voice: Option<String>,
    },
    ReviewAgentTool {
        id: String,
        revision: String,
        call_id: String,
        allow: bool,
    },
    StopAgentSession {
        id: String,
        revision: String,
    },
    McpState,
    SaveMcpConfig {
        config: McpConfig,
    },
    TestMcpServer,
    ServiceTools,
    ServiceToolHistory,
    CallServiceTool {
        name: String,
        #[ts(type = "unknown")]
        args: serde_json::Value,
    },
    GetSettings,
    ClassificationLibrary,
    DefaultClassificationPolicy,
    AnalyzeClassificationImpact {
        request: ClassificationImpactRequest,
    },
    PreviewLibraryClassification {
        requests: Vec<LibraryClassificationRequest>,
        fetch_metadata: bool,
    },
    ExecuteLibraryClassification {
        plan_id: String,
        item_ids: Vec<String>,
    },
    LibraryClassificationPlans,
    LibraryClassificationHistory,
    DiscardLibraryClassification {
        plan_id: String,
    },
    SaveClassificationPolicy {
        policy: ClassificationPolicy,
    },
    PreviewClassification {
        request: ClassificationPreviewRequest,
    },
    SaveSettings {
        settings: Settings,
    },
    SetSecret {
        key: String,
        value: String,
    },
    SecretStatus,
    TestConnection {
        provider: String,
    },
    Discover {
        query: String,
        kind: String,
        #[serde(default)]
        #[ts(optional = nullable)]
        provider: Option<MetadataProviderKind>,
    },
    Browse {
        request: BrowseRequest,
    },
    CatalogOptions {
        kind: String,
        region: Option<String>,
    },
    CatalogKeywords {
        query: String,
        page: u32,
    },
    SearchPeople {
        query: String,
        page: u32,
    },
    Genres {
        kind: String,
    },
    PersonDetails {
        id: u32,
        #[serde(default)]
        #[ts(optional = nullable)]
        provider: Option<MetadataProviderKind>,
    },
    SearchCollections {
        query: String,
        page: u32,
    },
    CollectionDetails {
        id: u32,
    },
    SubscribeCollection {
        id: u32,
        movie_ids: Vec<u32>,
    },
    DoubanComments {
        id: u32,
        kind: String,
        reviews: bool,
        page: u32,
    },
    MediaEpisodeGroups {
        id: u32,
        #[serde(default)]
        #[ts(optional = nullable)]
        provider: Option<MetadataProviderKind>,
    },
    MediaEpisodeGroup {
        id: u32,
        group_id: String,
        #[serde(default)]
        #[ts(optional = nullable)]
        provider: Option<MetadataProviderKind>,
    },
    MediaSeason {
        id: u32,
        season: u32,
        #[serde(default)]
        #[ts(optional = nullable)]
        provider: Option<MetadataProviderKind>,
    },
    Search {
        query: String,
    },
    SearchResources {
        query: String,
    },
    SearchResourcesWithQuery {
        query: ResourceQuery,
        #[serde(default)]
        #[ts(optional = nullable)]
        site_ids: Option<Vec<String>>,
        #[serde(default)]
        #[ts(optional = nullable)]
        include_prowlarr: Option<bool>,
        #[serde(default)]
        #[ts(optional = nullable)]
        page: Option<u32>,
    },
    SearchResourcesProgressively {
        query: ResourceQuery,
        site_ids: Option<Vec<String>>,
        include_prowlarr: Option<bool>,
        page: Option<u32>,
        request_id: String,
    },
    PreviewReleaseFilter {
        request: ReleaseFilterPreviewRequest,
    },
    ReleaseRuleLibrary,
    SaveReleaseRuleCatalog {
        catalog: ReleaseRuleCatalog,
    },
    PreviewReleaseRules {
        request: ReleaseRulePreviewRequest,
    },
    Sites,
    SiteSearchBudgets,
    SaveSite {
        config: SiteConfig,
        credential: Option<String>,
    },
    SaveSiteCookie {
        id: String,
        revision: String,
        cookie: String,
        user_agent: Option<String>,
    },
    DeleteSite {
        id: String,
    },
    TestSite {
        id: String,
    },
    Submit {
        #[serde(default)]
        category_id: Option<String>,
        release_id: String,
        media: Option<Media>,
        download_directory: Option<String>,
    },
    Downloads,
    PreviewDownloadRemoval {
        hash: String,
    },
    ConfirmDownloadRemoval {
        preview_id: String,
        delete_files: bool,
        confirmed: bool,
        confirmed_files: bool,
    },
    PreviewDownloadRemovalBatch {
        hashes: Vec<String>,
        #[serde(default)]
        downloader_id: Option<String>,
    },
    ConfirmDownloadRemovalBatch {
        preview_id: String,
        delete_files: bool,
        confirmed: bool,
        confirmed_files: bool,
    },
    DiscardDownloadRemoval {
        preview_id: String,
    },
    DownloadRemovals {
        page: u32,
    },
    CheckDownloadRemoval {
        id: String,
    },
    DownloadHistory,
    RemoveDownloadHistory {
        task_id: String,
        confirmed: bool,
    },
    ReconcileDownloads,
    BindDownload {
        task_id: String,
        hash: String,
    },
    AllowDownloadRetry {
        task_id: String,
        confirmed_absent: bool,
    },
    ControlDownload {
        hash: String,
        #[ts(type = "\"pause\" | \"resume\" | \"recheck\"")]
        action: String,
    },
    Dashboard,
    FindTmdbIdentity {
        media: Media,
    },
    PrepareDownloadLink {
        link: String,
        title: String,
    },
    SubmitArtistCollection {
        artist_id: String,
        release_id: String,
        download_directory: Option<String>,
        downloader_id: Option<String>,
        destination_fingerprint: String,
    },
    CommunitySubscriptions {
        query: String,
        page: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        filters: Option<crate::subscriptions::community::CommunitySubscriptionFilters>,
    },
    CommunitySubscriptionDraft {
        template: crate::subscriptions::community::CommunitySubscriptionTemplate,
    },
    SaveCommunitySubscription {
        share_id: u32,
        subscription: Box<Subscription>,
    },
    PublishCommunitySubscription {
        id: String,
        revision: String,
        title: String,
        comment: String,
        author: String,
    },
    WithdrawCommunitySubscription {
        id: u32,
    },
    FollowCommunityAuthor {
        author_id: String,
        following: bool,
    },
    RefreshFollowedCommunitySubscriptions,
    SystemSummary,
    SystemActivity,
    SystemProcesses,
    DownloaderStatistics,
    Jobs,
    CancelJob {
        id: String,
    },
    Subscriptions,
    SubscriptionOrder,
    SaveSubscriptionOrder {
        revision: String,
        ids: Vec<String>,
    },
    SubscriptionProgress,
    SubscriptionFiles {
        id: String,
    },
    SubscriptionActivity {
        id: String,
        history: bool,
        before: Option<String>,
    },
    SubscriptionSearchLog {
        id: String,
    },
    SubscriptionHistory {
        request: SubscriptionHistoryRequest,
    },
    CompleteSubscription {
        id: String,
        revision: String,
        basis: SubscriptionCompletionBasis,
    },
    RestoreSubscriptionHistory {
        id: String,
    },
    DeleteSubscriptionHistory {
        id: String,
    },
    ReconcileSubscriptionCompletions,
    SubscriptionCalendar {
        request: SubscriptionCalendarRequest,
    },
    RefreshSubscriptionCalendar {
        id: Option<String>,
    },
    RefreshSubscriptionMetadata {
        id: String,
    },
    SaveSubscription {
        subscription: Box<Subscription>,
    },
    SetSubscriptionsEnabled {
        revisions: std::collections::BTreeMap<String, String>,
        enabled: bool,
    },
    DeleteSubscription {
        id: String,
    },
    DeleteSubscriptions {
        revisions: std::collections::BTreeMap<String, String>,
    },
    RunSubscriptions,
    RefreshSubscriptions {
        kind: Option<SubscriptionRefreshKind>,
    },
    StartSubscriptionSearch {
        id: String,
    },
    SubscriptionSearchBatches {
        limit: u32,
    },
    CancelSubscriptionSearchBatch {
        id: String,
    },
    Acquisitions,
    ResolveAcquisition {
        id: String,
        accepted: bool,
        scope: Option<AcquisitionScope>,
    },
    RssFeeds,
    SaveRssFeed {
        feed: RssFeed,
        url: Option<String>,
        #[serde(default)]
        auth: Option<RssFeedAuth>,
    },
    DeleteRssFeed {
        id: String,
    },
    RunRss,
    Recognize {
        name: String,
    },
    PreviewRecognition {
        request: RecognitionPreviewRequest,
    },
    PreviewOrganization {
        hash: String,
        media: Media,
        minimum_size_mib: Option<u32>,
    },
    PreviewNaming {
        request: NamingPreviewRequest,
    },
    ExecuteOrganization {
        plan_id: String,
    },
    PostprocessTasks,
    PostprocessDetail {
        id: String,
    },
    RunPostprocessing,
    RetryPostprocess {
        id: String,
        rebuild: bool,
    },
    SkipPostprocess {
        id: String,
    },
    Library,
    OrganizationHistory {
        query: Option<String>,
        day: Option<String>,
        page: u32,
    },
    RemoveOrganizationHistory {
        ids: Vec<String>,
        confirmed: bool,
    },
    OrganizationHistorySources {
        ids: Vec<String>,
    },
    LibraryInventory,
    ScanLibrary,
    RemoteLibraryInventory {
        root_id: String,
    },
    ScanRemoteLibrary {
        root_id: String,
    },
    ScrapeRemoteLibraryFile {
        file: StorageFileDownloadRequest,
    },
    IdentifyRemoteLibraryFile {
        file: StorageFileDownloadRequest,
        media: Option<Box<Media>>,
    },
    RemoteLibraryWatch {
        root_id: String,
    },
    SetRemoteLibraryWatch {
        root_id: String,
        enabled: bool,
    },
    PreviewNfoImport {
        file_ids: Vec<String>,
    },
    ExecuteNfoImport {
        plan_id: String,
        file_ids: Vec<String>,
    },
    NfoImportPlans,
    NfoImportHistory,
    DiscardNfoImport {
        plan_id: String,
    },
    IdentifyLibraryFile {
        file_id: String,
        media_id: u32,
        kind: String,
        season: Option<u32>,
        episodes: Vec<u32>,
    },
    PreviewLibraryMatches {
        requests: Vec<LibraryMatchRequest>,
    },
    ExecuteLibraryMatches {
        plan_id: String,
        selections: Vec<LibraryMatchSelection>,
    },
    LibraryMatchPlans,
    LibraryMatchHistory,
    DiscardLibraryMatches {
        plan_id: String,
    },
    MediaDetails {
        id: u32,
        kind: String,
        #[serde(default)]
        #[ts(optional = nullable)]
        provider: Option<MetadataProviderKind>,
    },
    PreviewScrape {
        item_id: String,
        options: ScrapeOptions,
    },
    ExecuteScrape {
        plan_id: String,
    },
    ScrapePlans,
    DiscardScrapePlan {
        plan_id: String,
    },
    ScrapeHistory,
    PreviewScrapeBatch {
        requests: Vec<ScrapeBatchRequest>,
        nfo: bool,
        artwork: bool,
    },
    ExecuteScrapeBatch {
        batch_id: String,
        item_ids: Vec<String>,
    },
    ScrapeBatches,
    ScrapeBatchHistory,
    DiscardScrapeBatch {
        batch_id: String,
    },
    RefreshLibrary,
    ServerLibraryStatus,
    ServerLibraryItems {
        request: ServerBrowseRequest,
    },
    SyncServerLibrary,
    Notifications,
    ClearNotificationInbox,
    NotificationChannels,
    TelegramStatus,
    SaveTelegramConfig {
        config: TelegramConfig,
    },
    TestTelegramConnection,
    TelegramHistory {
        page: u32,
    },
    SaveNotificationChannel {
        config: NotificationChannelConfig,
        credential: Option<NotificationCredential>,
    },
    DeleteNotificationChannel {
        id: String,
    },
    TestNotificationChannel {
        id: String,
    },
    NotificationDeliveries {
        page: u32,
    },
    RetryNotificationDelivery {
        id: String,
        confirmed: bool,
    },
    CancelNotificationDelivery {
        id: String,
    },
    ProcessNotificationQueue,
    Webhooks,
    MediaServerCallbacks,
    SaveMediaServerCallbacks {
        config: CallbackConfig,
        token: Option<String>,
    },
    RotateMediaServerCallbackToken {
        revision: String,
    },
    MediaServerCallbackReceipts {
        page: u32,
    },
    WebhookReceipts {
        id: String,
        page: u32,
    },
    SaveWebhook {
        config: WebhookConfig,
        token: Option<String>,
    },
    RotateWebhookToken {
        id: String,
        revision: String,
    },
    DeleteWebhook {
        id: String,
        revision: String,
    },
    Workflows,
    ExportWorkflows,
    CommunityWorkflows {
        query: String,
        page: u32,
    },
    PublishCommunityWorkflow {
        id: String,
        revision: u32,
        title: String,
        comment: String,
        author: String,
    },
    WithdrawCommunityWorkflow {
        id: u32,
    },
    PreviewWorkflowImport {
        payload: String,
    },
    ImportWorkflows {
        payload: String,
    },
    SaveWorkflow {
        workflow: Workflow,
    },
    DeleteWorkflow {
        id: String,
    },
    RunWorkflow {
        id: String,
    },
    StartWorkflow {
        id: String,
    },
    WorkflowRuns {
        workflow_id: Option<String>,
        page: u32,
    },
    WorkflowRun {
        id: String,
    },
    WorkflowRuntime,
    ResumeWorkflow {
        id: String,
        decisions: Vec<WorkflowDecision>,
    },
    AbandonWorkflow {
        id: String,
    },
    Plugins,
    PluginCatalog,
    PluginEventHistory {
        plugin_id: Option<String>,
        page: u32,
    },
    ProcessPluginEvents,
    ResolvePluginEvent {
        id: String,
        revision: String,
        resolution: PluginEventResolution,
        confirmed: bool,
    },
    PluginConfiguration {
        id: String,
    },
    PluginUi {
        id: String,
        view: PluginUiView,
        #[serde(default)]
        key: String,
    },
    ListPluginDashboards {
        id: String,
    },
    PluginSidebarNav {
        id: String,
    },
    PluginSidebarEntries,
    SavePluginUi {
        update: PluginUiUpdate,
    },
    InvokePluginApi {
        request: PluginApiInvoke,
    },
    SavePluginConfiguration {
        configuration: PluginConfigurationUpdate,
    },
    ResetPluginConfiguration {
        id: String,
        installation_revision: String,
        revision: String,
    },
    PreviewPlugin {
        source: String,
    },
    InstallPlugin {
        token: String,
    },
    DiscardPluginPreview {
        token: String,
    },
    SetPluginEnabled {
        id: String,
        revision: String,
        enabled: bool,
    },
    UninstallPlugin {
        id: String,
        revision: String,
    },
    InvokePlugin {
        id: String,
        method: String,
        #[ts(type = "unknown")]
        params: serde_json::Value,
    },
}

// Type-only result map; every field corresponds to a CommandRequest variant.
#[derive(TS)]
pub struct CommandResults {
    pub storage_roots: Vec<StorageRoot>,
    pub storage_options: Vec<StorageOption>,
    pub storage_catalog: Vec<StorageCatalogEntry>,
    pub storage_usage: Option<StorageUsage>,
    pub storage_connections: Vec<StorageConnection>,
    pub save_storage_connection: StorageConnection,
    pub delete_storage_connection: (),
    pub test_storage_connection: String,
    pub begin_alipan_authorization: AliPanAuthorization,
    pub poll_alipan_authorization: AliPanAuthorizationStatus,
    pub begin_u115_authorization: AliPanAuthorization,
    pub begin_u115_browser_authorization: String,
    pub poll_u115_authorization: AliPanAuthorizationStatus,
    pub storage_remote_list: StoragePage,
    pub download_storage_remote_file: StorageFileDownload,
    pub storage_list: StoragePage,
    pub preview_storage_image: StorageImagePreview,
    pub download_storage_file: StorageFileDownload,
    pub start_storage_file_export: Job,
    pub start_storage_remote_file_export: Job,
    pub storage_export_manifest: StorageExportManifest,
    pub read_storage_export_chunk: StorageExportChunk,
    pub discard_storage_export: (),
    pub create_storage_directory: (),
    pub rename_storage_entry: (),
    pub preview_storage_delete: StorageDeleteReview,
    pub preview_storage_transfer: StorageTransferReview,
    pub execute_storage_transfer: Job,
    pub review_storage_organization: StorageOrganizationReview,
    pub recommend_storage_episode_pattern: String,
    pub execute_storage_organization: Job,
    pub delete_storage_entry: Job,
    pub intake_sources: Vec<IntakeSource>,
    pub save_intake_source: IntakeSource,
    pub delete_intake_source: (),
    pub start_intake_scan: Job,
    pub intake_entries: IntakePage,
    pub intake_entry: IntakeEntry,
    pub preview_intake_match: IntakeMatchReview,
    pub preview_intake_organization: IntakeEntry,
    pub execute_intake_entry: Job,
    pub retry_intake_entry: IntakeEntry,
    pub skip_intake_entry: IntakeEntry,
    pub music_recording_subscriptions: Vec<MusicRecordingSubscription>,
    pub save_music_recording_subscription: MusicRecordingSubscription,
    pub delete_music_recording_subscription: (),
    pub start_music_recording_subscription_search: Job,
    pub music_recording_subscription_progress: MusicRecordingSubscriptionProgress,
    pub music_recording_subscription_progresses: Vec<MusicRecordingSubscriptionProgress>,
    pub music_recording_subscription_runs: MusicRecordingSubscriptionRunPage,
    pub run_music_recording_subscriptions: (),
    pub reconcile_music_recording_subscription_completions: u32,
    pub music_recording_subscription_history: MusicRecordingSubscriptionHistoryPage,
    pub restore_music_recording_subscription_history: MusicRecordingSubscription,
    pub delete_music_recording_subscription_history: (),
    pub music_processing_policy: MusicProcessingSettings,
    pub save_music_processing_policy: MusicProcessingSettings,
    pub music_processing_tasks: MusicProcessingPage,
    pub music_processing_task: MusicProcessingTask,
    pub retry_music_processing: MusicProcessingTask,
    pub skip_music_processing: (),
    pub run_music_processing: (),
    pub music_server_presence: MusicServerPresence,
    pub music_server_album_status: MusicServerAlbumStatusPage,
    pub music_server_recording_presence: MusicServerRecordingPresence,
    pub music_server_recording_status: MusicServerRecordingStatusPage,
    pub music_subscriptions: Vec<MusicSubscription>,
    pub save_music_subscription: MusicSubscription,
    pub delete_music_subscription: (),
    pub start_music_subscription_search: Job,
    pub music_subscription_progress: Vec<MusicSubscriptionProgress>,
    pub music_subscription_runs: MusicSubscriptionRunPage,
    pub run_music_subscriptions: (),
    pub music_subscription_history: MusicSubscriptionHistoryPage,
    pub reconcile_music_subscription_completions: u32,
    pub restore_music_subscription_history: MusicSubscription,
    pub delete_music_subscription_history: (),
    pub music_acquisition_target: MusicAcquisitionTarget,
    pub search_music_resources: MusicResourceSearch,
    pub submit_music_resource: Job,
    pub music_acquisitions: MusicAcquisitionPage,
    pub music_recording_acquisition_target: MusicRecordingAcquisitionTarget,
    pub search_recording_resources: MusicRecordingResourceSearch,
    pub submit_recording_resource: Job,
    pub music_recording_acquisitions: MusicRecordingAcquisitionPage,
    pub music_album_coverage: MusicAlbumCoverage,
    pub music_download_source: MusicDownloadSource,
    pub scan_music_download: Job,
    pub music_tagging_destinations: MusicTaggingDestinationPage,
    pub music_tagging_plans: MusicTaggingPage,
    pub music_tagging_plan: MusicTaggingPlan,
    pub preview_music_tagging: MusicTaggingPlan,
    pub execute_music_tagging: Job,
    pub discard_music_tagging: (),
    pub music_organization_plans: MusicOrganizationPage,
    pub music_organization_plan: MusicOrganizationPlan,
    pub preview_music_organization: MusicOrganizationPlan,
    pub execute_music_organization: Job,
    pub discard_music_organization: (),
    pub music_recognition: MusicRecognitionState,
    pub recognize_music_batch: MusicBatchRecognitionRun,
    pub music_batch_recognition: MusicBatchRecognitionRun,
    pub music_batch_recognitions: MusicBatchRecognitionPage,
    pub music_recognition_candidates: MusicRecognitionCandidates,
    pub preview_music_recognition: MusicRecognitionReview,
    pub preview_music_cue_recognition: MusicRecognitionReview,
    pub confirm_music_recognition: MusicFileBinding,
    pub confirm_music_cue_track_recognition: MusicCueTrackBinding,
    pub delete_music_recognition: (),
    pub delete_music_cue_track_recognition: (),
    pub discard_music_recognition: (),
    pub music_recognition_cache: MusicRecognitionCachePage,
    pub delete_music_recognition_cache: (),
    pub clear_music_recognition_cache: (),
    pub music_library: MusicLibraryPage,
    pub music_library_groups: MusicLibraryGroupPage,
    pub scan_music_library: Job,
    pub set_music_library_watching: MusicLibraryPage,
    pub music_search: MusicSearchPage,
    pub lookup_music_lyrics: MusicLyricsLookup,
    pub scrape_music_lyrics: MusicLyricsScrapeResult,
    pub scrape_music_library_lyrics_batch: MusicLyricsBatchResult,
    pub music_explore: MusicExplorePage,
    pub music_recordings: MusicRecordingPage,
    pub music_recording: MusicRecording,
    pub music_recording_releases: MusicRecordingReleasePage,
    pub music_album: MusicAlbumDetails,
    pub music_artist: MusicArtistDetails,
    pub music_album_edition: MusicAlbumDetails,
    pub music_album_releases: MusicReleasePage,
    pub music_artist_albums: MusicArtistAlbumPage,
    pub save_music_artist_subscriptions: MusicArtistSubscriptionResult,
    pub export_subscriptions: String,
    pub preview_subscription_import: SubscriptionImportPreview,
    pub import_subscriptions: SubscriptionImportResult,
    pub site_statistics: Vec<SiteStatistics>,
    pub start_site_statistics: Job,
    pub site_statistics_policy: SiteStatisticsPolicy,
    pub save_site_statistics_policy: SiteStatisticsPolicy,
    pub database_backup_state: BackupState,
    pub save_database_backup_policy: BackupState,
    pub database_backups: BackupPage,
    pub start_database_backup: Job,
    pub verify_database_backup: BackupVerification,
    pub delete_database_backup: (),
    pub export_profile: String,
    pub preview_profile_import: ProfileImportPreview,
    pub import_profile: ProfileImportResult,
    pub search_subtitles: Vec<SubtitleResult>,
    pub search_site_subtitles: Vec<SubtitleResult>,
    pub download_site_subtitle: SubtitleDownload,
    pub release_subtitles: Vec<SubtitleResult>,
    pub download_release_subtitle: SubtitleDownload,
    pub download_subtitle: SubtitleDownload,
    pub save_library_subtitle: String,
    pub save_remote_library_subtitle: String,
    pub start_site_rss: Job,
    pub site_rss_review: SiteRssReview,
    pub save_site_rss: SiteRssResult,
    pub discard_site_rss: (),
    pub cookiecloud: CookieCloudState,
    pub save_cookiecloud: CookieCloudState,
    pub start_cookiecloud_preview: Job,
    pub cookiecloud_review: CookieCloudReview,
    pub apply_cookiecloud_preview: CookieCloudResult,
    pub discard_cookiecloud_preview: (),
    pub mcp_clients: Vec<McpClient>,
    pub save_mcp_client: McpClient,
    pub delete_mcp_client: (),
    pub discover_mcp_client: McpClient,
    pub mcp_client_tools: Vec<McpClientTool>,
    pub model_providers: Vec<ModelProvider>,
    pub save_model_provider: ModelProvider,
    pub delete_model_provider: (),
    pub model_catalog: Vec<String>,
    pub test_model_provider: ModelTest,
    pub agent_sessions: AgentSessionPage,
    pub transcribe_agent_audio: String,
    pub speak_agent_message: String,
    pub agent_session: AgentSession,
    pub set_agent_provider: AgentSession,
    pub create_agent_session: AgentSession,
    pub rename_agent_session: AgentSession,
    pub delete_agent_session: (),
    pub send_agent_message: AgentSession,
    pub review_agent_tool: AgentSession,
    pub stop_agent_session: AgentSession,
    pub mcp_state: McpState,
    pub save_mcp_config: McpState,
    pub test_mcp_server: McpTestResult,
    pub service_tools: Vec<ServiceTool>,
    pub service_tool_history: Vec<ServiceToolCall>,
    #[ts(type = "unknown")]
    pub call_service_tool: serde_json::Value,
    pub classification_library: ClassificationLibrary,
    pub default_classification_policy: ClassificationPolicy,
    pub analyze_classification_impact: ClassificationImpact,
    pub preview_library_classification: LibraryClassificationPlan,
    pub execute_library_classification: LibraryClassificationResult,
    pub library_classification_plans: Vec<LibraryClassificationPlan>,
    pub library_classification_history: Vec<LibraryClassificationResult>,
    pub discard_library_classification: (),
    pub save_classification_policy: ClassificationState,
    pub preview_classification: ClassificationEvaluation,
    pub media_server_connections: Vec<MediaServerInstance>,
    pub save_media_server_connection: MediaServerInstance,
    pub delete_media_server_connection: (),
    pub test_media_server_connection: (),
    pub media_server_libraries: Vec<ServerLibrary>,
    pub server_library_status_on: ServerLibraryStatus,
    pub sync_server_library_on: Job,
    pub refresh_server_library_on: (),
    pub server_media_availability: Vec<ServerMediaAvailability>,
    pub server_media_playback_link: ServerMediaPlaybackLink,
    pub server_media_artwork: Option<ServerMediaArtwork>,
    pub server_continue_watching: Vec<ServerPlaybackItem>,
    pub server_recently_added: Vec<ServerPlaybackItem>,
    pub server_playback_for_user: Vec<ServerPlaybackItem>,
    pub server_media_counts: MediaStatistics,
    pub downloader_connections: DownloaderConnections,
    pub download_destination: DownloadDestination,
    pub submit_reviewed: Job,
    pub save_downloader_connection: DownloaderInstance,
    pub delete_downloader_connection: (),
    pub set_default_downloader: (),
    pub test_downloader_connection: String,
    pub downloads_on: Vec<Download>,
    pub control_download_on: (),
    pub batch_control_downloads: DownloadBatchControlResult,
    pub control_download_queue: (),
    pub preview_download_removal_on: DownloadRemovalPreview,
    pub preview_organization_on: OrganizationPlan,
    pub submit_on: Job,
    pub source_directories: SourceDirectoryPolicy,
    pub save_source_directories: SourceDirectoryPolicy,
    pub preview_source_organization: SourceOrganizationPreview,
    pub torrent_settings: TorrentSettings,
    pub preview_torrent_settings: TorrentSettingsReview,
    pub confirm_torrent_settings: TorrentSettingsResult,
    pub discard_torrent_settings: (),
    pub torrent_settings_history: TorrentSettingsHistory,
    pub check_torrent_settings: TorrentSettingsResult,
    pub torrent_content: TorrentContent,
    pub set_torrent_content: TorrentContent,
    pub get_settings: Settings,
    pub save_settings: (),
    pub set_secret: (),
    pub secret_status: HashMap<String, bool>,
    pub test_connection: String,
    pub discover: Vec<Media>,
    pub browse: MediaPage,
    pub catalog_options: CatalogOptions,
    pub catalog_keywords: CatalogKeywordPage,
    pub genres: Vec<Genre>,
    pub person_details: PersonDetails,
    pub search_people: PersonPage,
    pub search_collections: CollectionPage,
    pub collection_details: CollectionDetails,
    pub subscribe_collection: WorkflowSubscriptionResult,
    pub douban_comments: DoubanCommentPage,
    pub media_season: SeasonMetadata,
    pub media_episode_groups: Vec<EpisodeGroupSummary>,
    pub media_episode_group: EpisodeGroupDetails,
    pub search: Vec<Release>,
    pub search_resources: ResourceSearchResult,
    pub search_resources_with_query: ResourceSearchResult,
    pub search_resources_progressively: ResourceSearchResult,
    pub preview_release_filter: ReleaseFilterPreview,
    pub release_rule_library: ReleaseRuleLibrary,
    pub save_release_rule_catalog: ReleaseRuleCatalog,
    pub preview_release_rules: ReleaseRuleDecision,
    pub sites: Vec<Site>,
    pub site_search_budgets: Vec<SiteSearchBudgetStatus>,
    pub save_site: Site,
    pub save_site_cookie: Site,
    pub delete_site: (),
    pub test_site: Site,
    pub submit: Job,
    pub downloads: Vec<Download>,
    pub preview_download_removal: DownloadRemovalPreview,
    pub confirm_download_removal: DownloadRemoval,
    pub preview_download_removal_batch: DownloadRemovalBatchPreview,
    pub confirm_download_removal_batch: DownloadRemovalBatchResult,
    pub discard_download_removal: (),
    pub download_removals: DownloadRemovalPage,
    pub check_download_removal: DownloadRemoval,
    pub download_history: DownloadHistory,
    pub remove_download_history: (),
    pub reconcile_downloads: DownloadReconciliation,
    pub bind_download: (),
    pub allow_download_retry: (),
    pub control_download: (),
    pub dashboard: Dashboard,
    pub find_tmdb_identity: Vec<Media>,
    pub prepare_download_link: Release,
    pub submit_artist_collection: Job,
    pub community_subscriptions: Vec<crate::subscriptions::community::CommunitySubscription>,
    pub community_subscription_draft: Subscription,
    pub save_community_subscription: (),
    pub publish_community_subscription: (),
    pub withdraw_community_subscription: (),
    pub follow_community_author: (),
    pub refresh_followed_community_subscriptions:
        crate::subscriptions::community::CommunitySubscriptionRefresh,
    pub system_summary: crate::dashboard::SystemSummary,
    pub system_activity: crate::dashboard::SystemActivity,
    pub system_processes: Vec<crate::dashboard::SystemProcess>,
    pub downloader_statistics: Option<DownloaderStatistics>,
    pub jobs: Vec<Job>,
    pub cancel_job: (),
    pub subscriptions: Vec<Subscription>,
    pub subscription_order: crate::subscriptions::SubscriptionOrder,
    pub save_subscription_order: crate::subscriptions::SubscriptionOrder,
    pub subscription_progress: Vec<SubscriptionProgress>,
    pub subscription_files: SubscriptionFiles,
    pub subscription_activity: SubscriptionActivityPage,
    pub subscription_search_log: String,
    pub subscription_history: SubscriptionHistoryPage,
    pub complete_subscription: SubscriptionHistory,
    pub restore_subscription_history: Subscription,
    pub delete_subscription_history: (),
    pub reconcile_subscription_completions: u32,
    pub subscription_calendar: SubscriptionCalendarPage,
    pub refresh_subscription_calendar: Job,
    pub refresh_subscription_metadata: SubscriptionMetadata,
    pub save_subscription: (),
    pub set_subscriptions_enabled: u32,
    pub delete_subscription: (),
    pub delete_subscriptions: u32,
    pub run_subscriptions: (),
    pub refresh_subscriptions: Job,
    pub start_subscription_search: Job,
    pub subscription_search_batches: Vec<SubscriptionSearchBatch>,
    pub cancel_subscription_search_batch: SubscriptionSearchBatch,
    pub acquisitions: Vec<SubscriptionAcquisition>,
    pub resolve_acquisition: (),
    pub rss_feeds: Vec<RssFeed>,
    pub save_rss_feed: (),
    pub delete_rss_feed: (),
    pub run_rss: (),
    pub recognize: ReleaseRecognition,
    pub preview_recognition: RecognitionPreview,
    pub preview_organization: OrganizationPlan,
    pub preview_naming: String,
    pub execute_organization: Job,
    pub postprocess_tasks: Vec<PostprocessTask>,
    pub postprocess_detail: PostprocessDetail,
    pub run_postprocessing: (),
    pub retry_postprocess: (),
    pub skip_postprocess: (),
    pub library: Vec<LibraryItem>,
    pub organization_history: OrganizationHistory,
    pub remove_organization_history: (),
    pub organization_history_sources: OrganizationHistorySources,
    pub library_inventory: LibraryInventory,
    pub scan_library: LibraryScanReport,
    pub remote_library_inventory: Option<RemoteLibraryInventory>,
    pub scan_remote_library: RemoteLibraryInventory,
    pub scrape_remote_library_file: (),
    pub identify_remote_library_file: RemoteLibraryFile,
    pub remote_library_watch: bool,
    pub set_remote_library_watch: (),
    pub preview_nfo_import: NfoImportPlan,
    pub execute_nfo_import: NfoImportResult,
    pub nfo_import_plans: Vec<NfoImportPlan>,
    pub nfo_import_history: Vec<NfoImportResult>,
    pub discard_nfo_import: (),
    pub identify_library_file: LibraryItem,
    pub preview_library_matches: LibraryMatchPlan,
    pub execute_library_matches: LibraryMatchResult,
    pub library_match_plans: Vec<LibraryMatchPlan>,
    pub library_match_history: Vec<LibraryMatchResult>,
    pub discard_library_matches: (),
    pub media_details: MediaMetadata,
    pub preview_scrape: ScrapePlan,
    pub execute_scrape: ScrapeResult,
    pub scrape_plans: Vec<ScrapePlan>,
    pub discard_scrape_plan: (),
    pub scrape_history: Vec<ScrapeResult>,
    pub preview_scrape_batch: ScrapeBatch,
    pub execute_scrape_batch: ScrapeBatch,
    pub scrape_batches: Vec<ScrapeBatch>,
    pub scrape_batch_history: Vec<ScrapeBatch>,
    pub discard_scrape_batch: (),
    pub refresh_library: (),
    pub server_library_status: ServerLibraryStatus,
    pub server_library_items: ServerMediaPage,
    pub sync_server_library: Job,
    pub notifications: Vec<Notification>,
    pub clear_notification_inbox: (),
    pub notification_channels: Vec<NotificationChannel>,
    pub telegram_status: TelegramStatus,
    pub save_telegram_config: TelegramStatus,
    pub test_telegram_connection: TelegramConnectionTest,
    pub telegram_history: TelegramHistoryPage,
    pub save_notification_channel: NotificationChannel,
    pub delete_notification_channel: (),
    pub test_notification_channel: NotificationDelivery,
    pub notification_deliveries: NotificationDeliveryPage,
    pub retry_notification_delivery: (),
    pub cancel_notification_delivery: (),
    pub process_notification_queue: u32,
    pub webhooks: Vec<Webhook>,
    pub media_server_callbacks: CallbackStatus,
    pub save_media_server_callbacks: CallbackStatus,
    pub rotate_media_server_callback_token: CallbackToken,
    pub media_server_callback_receipts: CallbackReceiptPage,
    pub webhook_receipts: WebhookReceiptPage,
    pub save_webhook: Webhook,
    pub rotate_webhook_token: WebhookToken,
    pub delete_webhook: (),
    pub workflows: Vec<Workflow>,
    pub export_workflows: String,
    pub community_workflows: Vec<crate::workflows::CommunityWorkflow>,
    pub publish_community_workflow: (),
    pub withdraw_community_workflow: (),
    pub preview_workflow_import: WorkflowImportPreview,
    pub import_workflows: WorkflowImportResult,
    pub save_workflow: Workflow,
    pub delete_workflow: (),
    pub run_workflow: Job,
    pub start_workflow: WorkflowRun,
    pub workflow_runs: WorkflowRunPage,
    pub workflow_run: WorkflowRun,
    pub workflow_runtime: Vec<WorkflowRuntime>,
    pub resume_workflow: WorkflowRun,
    pub abandon_workflow: (),
    pub plugins: Vec<PluginManifest>,
    pub plugin_catalog: Vec<PluginInfo>,
    pub plugin_event_history: PluginEventPage,
    pub process_plugin_events: (),
    pub resolve_plugin_event: PluginEventDelivery,
    pub plugin_configuration: PluginConfiguration,
    pub plugin_ui: PluginUiSnapshot,
    pub list_plugin_dashboards: Vec<PluginDashboardMeta>,
    pub plugin_sidebar_nav: Vec<PluginMenuEntry>,
    pub plugin_sidebar_entries: Vec<PluginSidebarEntry>,
    pub save_plugin_ui: PluginUiSnapshot,
    #[ts(type = "unknown")]
    pub invoke_plugin_api: serde_json::Value,
    pub save_plugin_configuration: PluginConfiguration,
    pub reset_plugin_configuration: PluginConfiguration,
    pub preview_plugin: PluginInstallPreview,
    pub install_plugin: PluginInfo,
    pub discard_plugin_preview: (),
    pub set_plugin_enabled: PluginInfo,
    pub uninstall_plugin: (),
    #[ts(type = "unknown")]
    pub invoke_plugin: serde_json::Value,
}

fn json<T: Serialize>(value: T) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(value)?)
}
// Intake configuration shares a gate with filesystem publication. Waiting for
// a large transfer must not occupy the daemon's asynchronous command workers.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| AppError::new("internal", "The application task failed."))?
}
impl Engine {
    /// Keep recursive tool dispatch outside the large command future. A service
    /// tool may invoke this boundary again, so nesting whole dispatcher frames
    /// can otherwise overflow a desktop/runtime worker's stack in debug builds.
    pub fn execute(
        self: &Arc<Self>,
        command: CommandRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<serde_json::Value>> + Send + '_>>
    {
        match command {
            CommandRequest::CallServiceTool { name, args } => {
                Box::pin(async move { self.call_service_tool(&name, &args).await })
            }
            CommandRequest::TorrentSettings {
                hash,
                downloader_id,
            } => Box::pin(async move {
                json(
                    self.torrent_settings(&hash, downloader_id.as_deref())
                        .await?,
                )
            }),
            CommandRequest::PreviewTorrentSettings {
                hash,
                downloader_id,
                revision,
                patch,
            } => Box::pin(async move {
                json(
                    self.preview_torrent_settings(
                        &hash,
                        downloader_id.as_deref(),
                        &revision,
                        patch,
                    )
                    .await?,
                )
            }),
            CommandRequest::ConfirmTorrentSettings {
                review_id,
                confirmed_move,
            } => Box::pin(async move {
                json(
                    self.confirm_torrent_settings(&review_id, confirmed_move)
                        .await?,
                )
            }),
            CommandRequest::CheckTorrentSettings { id } => {
                Box::pin(async move { json(self.check_torrent_settings(&id).await?) })
            }
            command => Box::pin(self.execute_command(command)),
        }
    }

    async fn execute_command(
        self: &Arc<Self>,
        command: CommandRequest,
    ) -> Result<serde_json::Value> {
        use CommandRequest::*;
        match command {
            StorageRoots => {
                let engine = self.clone();
                json(blocking(move || engine.storage_roots()).await?)
            }
            StorageOptions => json(self.storage_options()?),
            StorageCatalog => json(self.storage_catalog()),
            StorageUsage => json(self.storage_usage().await?),
            StorageConnections => json(self.storage_connections()?),
            SaveStorageConnection {
                config,
                credentials,
            } => {
                let engine = self.clone();
                json(blocking(move || engine.save_storage_connection(config, credentials)).await?)
            }
            DeleteStorageConnection { id, revision } => {
                let engine = self.clone();
                json(blocking(move || engine.delete_storage_connection(&id, &revision)).await?)
            }
            TestStorageConnection { id } => json(self.test_storage_connection(&id).await?),
            BeginAlipanAuthorization { connection_id } => {
                json(self.begin_alipan_authorization(&connection_id).await?)
            }
            PollAlipanAuthorization { connection_id } => {
                json(self.poll_alipan_authorization(&connection_id).await?)
            }
            BeginU115Authorization { connection_id } => {
                json(self.begin_u115_authorization(&connection_id).await?)
            }
            BeginU115BrowserAuthorization {
                connection_id,
                broker_url,
            } => json(
                self.begin_u115_browser_authorization(&connection_id, &broker_url)
                    .await?,
            ),
            PollU115Authorization { connection_id } => {
                json(self.poll_u115_authorization(&connection_id).await?)
            }
            StorageRemoteList { request } => json(self.storage_remote_list(request).await?),
            DownloadStorageRemoteFile { request } => {
                json(self.download_storage_remote_file(request).await?)
            }
            StorageList { request } => {
                let engine = self.clone();
                json(blocking(move || engine.storage_list(request)).await?)
            }
            PreviewStorageImage { request } => {
                if is_remote_root(&request.root_id) {
                    return json(self.preview_storage_remote_image(request).await?);
                }
                let engine = self.clone();
                json(blocking(move || engine.preview_storage_image(request)).await?)
            }
            DownloadStorageFile { request } => {
                let engine = self.clone();
                json(blocking(move || engine.download_storage_file(request)).await?)
            }
            StartStorageFileExport { request } => {
                let engine = self.clone();
                json(blocking(move || engine.start_storage_file_export(request)).await?)
            }
            StartStorageRemoteFileExport { request } => {
                json(self.start_storage_remote_file_export(request).await?)
            }
            StorageExportManifest { job_id } => {
                let engine = self.clone();
                json(blocking(move || engine.storage_export_manifest(&job_id)).await?)
            }
            ReadStorageExportChunk { request } => {
                let engine = self.clone();
                json(blocking(move || engine.read_storage_export_chunk(request)).await?)
            }
            DiscardStorageExport { job_id } => {
                let engine = self.clone();
                json(blocking(move || engine.discard_storage_export(&job_id)).await?)
            }
            CreateStorageDirectory { request } => {
                if is_remote_root(&request.root_id) {
                    return json(self.create_storage_remote_directory(request).await?);
                }
                let engine = self.clone();
                json(blocking(move || engine.create_storage_directory(request)).await?)
            }
            RenameStorageEntry { request } => {
                if is_remote_root(&request.root_id) {
                    return json(self.rename_storage_remote_entry(request).await?);
                }
                let engine = self.clone();
                json(blocking(move || engine.rename_storage_entry(request)).await?)
            }
            PreviewStorageTransfer { request } => {
                json(self.preview_storage_transfer(request).await?)
            }
            ReviewStorageOrganization { request } => {
                json(self.review_storage_organization(request).await?)
            }
            RecommendStorageEpisodePattern { sources } => {
                json(self.recommend_storage_episode_pattern(sources).await?)
            }
            ExecuteStorageOrganization {
                review_id,
                confirmed,
            } => json(self.execute_storage_organization(review_id, confirmed)?),
            ExecuteStorageTransfer { review, confirmed } => {
                if !confirmed {
                    return Err(AppError::new(
                        "storage_confirmation",
                        "Review and confirm the transfer.",
                    ));
                }
                json(self.execute_storage_transfer(review).await?)
            }
            PreviewStorageDelete { request } => {
                if is_remote_root(&request.root_id) {
                    return json(self.preview_storage_remote_delete(request).await?);
                }
                let engine = self.clone();
                json(blocking(move || engine.preview_storage_delete(request)).await?)
            }
            DeleteStorageEntry { request } => {
                let engine = self.clone();
                json(blocking(move || engine.delete_storage_entry(request)).await?)
            }
            IntakeSources => json(self.intake_sources()?),
            SaveIntakeSource { source } => {
                let engine = self.clone();
                json(blocking(move || engine.save_intake_source(source)).await?)
            }
            DeleteIntakeSource { id, revision } => {
                let engine = self.clone();
                json(blocking(move || engine.delete_intake_source(&id, &revision)).await?)
            }
            StartIntakeScan { request } => json(self.start_intake_scan(request)?),
            IntakeEntries { request } => json(self.intake_entries(request)?),
            IntakeEntry { id } => json(self.intake_entry(&id)?),
            PreviewIntakeMatch { request } => json(self.preview_intake_match(request).await?),
            PreviewIntakeOrganization { request } => {
                json(self.preview_intake_organization(request).await?)
            }
            ExecuteIntakeEntry { request } => {
                let engine = self.clone();
                json(blocking(move || engine.execute_intake_entry(request)).await?)
            }
            RetryIntakeEntry { request } => {
                let engine = self.clone();
                json(blocking(move || engine.retry_intake_entry(request)).await?)
            }
            SkipIntakeEntry { request } => {
                let engine = self.clone();
                json(blocking(move || engine.skip_intake_entry(request)).await?)
            }
            MusicProcessingPolicy => json(self.music_processing_policy()?),
            SaveMusicProcessingPolicy {
                policy,
                expected_revision,
            } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || {
                        engine.save_music_processing_policy(policy, &expected_revision)
                    })
                    .await
                    .map_err(|_| {
                        AppError::new("internal", "Music processing settings could not be saved.")
                    })??,
                )
            }
            MusicProcessingTasks { page } => json(self.music_processing_tasks(page)?),
            MusicProcessingTask { task_id } => json(self.music_processing_task(&task_id)?),
            RetryMusicProcessing {
                task_id,
                expected_revision,
                confirmed,
                rebuild,
            } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || {
                        engine.retry_music_processing(
                            &task_id,
                            &expected_revision,
                            confirmed,
                            rebuild,
                        )
                    })
                    .await
                    .map_err(|_| {
                        AppError::new("internal", "Music processing could not be resumed.")
                    })??,
                )
            }
            SkipMusicProcessing {
                task_id,
                expected_revision,
            } => json(self.skip_music_processing(&task_id, &expected_revision)?),
            RunMusicProcessing => json(self.schedule_postprocessing()?),
            MusicServerPresence { target_id } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || engine.music_server_presence(&target_id))
                        .await
                        .map_err(|_| {
                            AppError::new(
                                "internal",
                                "Music server availability could not be read.",
                            )
                        })??,
                )
            }
            MusicRecordingSubscriptions => json(self.music_recording_subscriptions()?),
            SaveMusicRecordingSubscription { request } => {
                json(self.save_music_recording_subscription(request)?)
            }
            DeleteMusicRecordingSubscription {
                id,
                expected_revision,
            } => json(self.delete_music_recording_subscription(&id, &expected_revision)?),
            StartMusicRecordingSubscriptionSearch { id } => {
                json(self.start_music_recording_subscription_search(&id)?)
            }
            MusicRecordingSubscriptionProgress { id } => {
                json(self.music_recording_subscription_progress(&id)?)
            }
            MusicRecordingSubscriptionProgresses => {
                json(self.music_recording_subscription_progresses()?)
            }
            MusicRecordingSubscriptionRuns { id, page } => {
                json(self.music_recording_subscription_runs(id.as_deref(), page)?)
            }
            RunMusicRecordingSubscriptions => {
                json(self.run_music_recording_subscriptions(true).await?)
            }
            ReconcileMusicRecordingSubscriptionCompletions => {
                json(self.reconcile_music_recording_subscription_completions()?)
            }
            MusicRecordingSubscriptionHistory { request } => {
                json(self.music_recording_subscription_history(&request)?)
            }
            RestoreMusicRecordingSubscriptionHistory {
                id,
                expected_revision,
                confirmed,
            } => json(self.restore_music_recording_subscription_history(
                &id,
                &expected_revision,
                confirmed,
            )?),
            DeleteMusicRecordingSubscriptionHistory {
                id,
                expected_revision,
                confirmed,
            } => json(self.delete_music_recording_subscription_history(
                &id,
                &expected_revision,
                confirmed,
            )?),
            MusicSubscriptions => json(self.music_subscriptions()?),
            SaveMusicSubscription { request } => json(self.save_music_subscription(request)?),
            DeleteMusicSubscription {
                id,
                expected_revision,
            } => json(self.delete_music_subscription(&id, &expected_revision)?),
            StartMusicSubscriptionSearch { id } => json(self.start_music_subscription_search(&id)?),
            MusicSubscriptionProgress => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || engine.music_subscription_progress())
                        .await
                        .map_err(|_| {
                            AppError::new(
                                "internal",
                                "The music subscription progress worker failed.",
                            )
                        })??,
                )
            }
            MusicSubscriptionRuns {
                subscription_id,
                page,
            } => json(self.music_subscription_runs(subscription_id.as_deref(), page)?),
            RunMusicSubscriptions => json(self.run_music_subscriptions(true).await?),
            MusicSubscriptionHistory { request } => {
                json(self.music_subscription_history(&request)?)
            }
            ReconcileMusicSubscriptionCompletions => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || {
                        engine.reconcile_music_subscription_completions()
                    })
                    .await
                    .map_err(|_| {
                        AppError::new("internal", "The album completion worker failed.")
                    })??,
                )
            }
            MusicServerAlbumStatus { request } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || {
                        engine.music_server_presence_batch(&request.target_ids)
                    })
                    .await
                    .map_err(|_| {
                        AppError::new(
                            "internal",
                            "Batch album server availability could not be read.",
                        )
                    })??,
                )
            }
            MusicServerRecordingPresence { target_id } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || {
                        engine.music_server_recording_presence(&target_id)
                    })
                    .await
                    .map_err(|_| {
                        AppError::new(
                            "internal",
                            "Recording server availability could not be read.",
                        )
                    })??,
                )
            }
            MusicServerRecordingStatus { request } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || {
                        engine.music_server_recording_status(&request.target_ids)
                    })
                    .await
                    .map_err(|_| {
                        AppError::new(
                            "internal",
                            "Batch recording server availability could not be read.",
                        )
                    })??,
                )
            }
            RestoreMusicSubscriptionHistory {
                id,
                expected_revision,
                confirmed,
            } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || {
                        engine.restore_music_subscription_history(
                            &id,
                            &expected_revision,
                            confirmed,
                        )
                    })
                    .await
                    .map_err(|_| {
                        AppError::new("internal", "The album restoration worker failed.")
                    })??,
                )
            }
            DeleteMusicSubscriptionHistory {
                id,
                expected_revision,
                confirmed,
            } => {
                json(self.delete_music_subscription_history(&id, &expected_revision, confirmed)?)
            }
            MusicAcquisitionTarget {
                album_id,
                release_id,
            } => json(
                self.music_acquisition_target(&album_id, &release_id)
                    .await?,
            ),
            SearchMusicResources {
                target_id,
                query,
                policy,
            } => json(
                self.search_music_resources_with_policy(
                    &target_id,
                    query.as_deref(),
                    policy.unwrap_or_default(),
                )
                .await?,
            ),
            SubmitMusicResource(request) => {
                json(self.submit_music_resource_reviewed(request).await?)
            }
            MusicAcquisitions { page } => json(self.music_acquisitions(page)?),
            MusicRecordingAcquisitionTarget { recording_id } => json(
                self.music_recording_acquisition_target(&recording_id)
                    .await?,
            ),
            SearchRecordingResources {
                target_id,
                query,
                policy,
            } => json(
                self.search_recording_resources_with_policy(
                    &target_id,
                    query.as_deref(),
                    policy.unwrap_or_default(),
                )
                .await?,
            ),
            SubmitRecordingResource(request) => {
                json(self.submit_recording_resource_reviewed(request).await?)
            }
            MusicRecordingAcquisitions { page } => json(self.music_recording_acquisitions(page)?),
            MusicAlbumCoverage { target_id } => {
                let engine = self.clone();
                let coverage =
                    tokio::task::spawn_blocking(move || engine.music_album_coverage(&target_id))
                        .await
                        .map_err(|_| {
                            AppError::new("internal", "The album coverage worker failed.")
                        })??;
                json(coverage)
            }
            MusicDownloadSource { task_id } => json(self.music_download_source(&task_id)?),
            ScanMusicDownload { task_id } => json(self.scan_music_download(&task_id).await?),
            MusicTaggingDestinations { page } => json(self.music_tagging_destinations(page)?),
            MusicTaggingPlans { page } => json(self.music_tagging_plans(page)?),
            MusicTaggingPlan { plan_id } => json(self.music_tagging_plan(&plan_id)?),
            PreviewMusicTagging {
                destination_ids,
                text_policy,
                cover_policy,
                cover_source,
                cover_path,
            } => json(
                self.preview_music_tagging(
                    destination_ids,
                    text_policy,
                    cover_policy,
                    cover_source,
                    cover_path,
                )
                .await?,
            ),
            ExecuteMusicTagging {
                plan_id,
                revision,
                confirmed,
            } => json(
                self.execute_music_tagging(&plan_id, &revision, confirmed)
                    .await?,
            ),
            DiscardMusicTagging {
                plan_id,
                revision,
                confirmed,
            } => json(self.discard_music_tagging(&plan_id, &revision, confirmed)?),
            MusicOrganizationPlans { page } => json(self.music_organization_plans(page)?),
            MusicOrganizationPlan { id } => json(self.music_organization_plan(&id)?),
            PreviewMusicOrganization {
                file_ids,
                destination,
                template,
                include_companions,
            } => json(
                self.preview_music_organization(
                    file_ids,
                    &destination,
                    &template,
                    include_companions,
                )
                .await?,
            ),
            ExecuteMusicOrganization { plan_id, confirmed } => {
                json(self.execute_music_organization(&plan_id, confirmed).await?)
            }
            DiscardMusicOrganization {
                plan_id,
                revision,
                confirmed,
            } => json(self.discard_music_organization(&plan_id, &revision, confirmed)?),
            MusicRecognition { file_id } => json(self.music_recognition(&file_id).await?),
            RecognizeMusicBatch { file_ids } => json(self.recognize_music_batch(file_ids).await?),
            MusicBatchRecognition { id } => json(self.music_batch_recognition(&id)?),
            MusicBatchRecognitions { page } => json(self.music_batch_recognitions(page)?),
            MusicRecognitionCandidates {
                file_id,
                query,
                page,
                fingerprint,
            } => json(if fingerprint == Some(true) {
                self.music_fingerprint_candidates(&file_id, query.as_deref(), page)
                    .await?
            } else {
                self.music_recognition_candidates(&file_id, query.as_deref(), page)
                    .await?
            }),
            PreviewMusicRecognition {
                file_id,
                album_id,
                release_id,
                track_id,
            } => json(
                self.preview_music_recognition(&file_id, &album_id, &release_id, &track_id)
                    .await?,
            ),
            PreviewMusicCueRecognition {
                file_id,
                cue_track_number,
                album_id,
                release_id,
                track_id,
            } => json(
                self.preview_music_cue_recognition(
                    &file_id,
                    cue_track_number,
                    &album_id,
                    &release_id,
                    &track_id,
                )
                .await?,
            ),
            ConfirmMusicRecognition {
                review_id,
                confirmed,
                correction,
            } => json(
                self.confirm_music_recognition(&review_id, confirmed, correction)
                    .await?,
            ),
            ConfirmMusicCueTrackRecognition {
                review_id,
                confirmed,
                correction,
            } => json(
                self.confirm_music_cue_track_recognition(&review_id, confirmed, correction)
                    .await?,
            ),
            DeleteMusicRecognition {
                file_id,
                revision,
                confirmed,
            } => json(self.delete_music_recognition(&file_id, &revision, confirmed)?),
            DeleteMusicCueTrackRecognition {
                file_id,
                cue_track_number,
                revision,
                confirmed,
            } => json(self.delete_music_cue_track_recognition(
                &file_id,
                cue_track_number,
                &revision,
                confirmed,
            )?),
            DiscardMusicRecognition { review_id } => {
                json(self.discard_music_recognition(&review_id)?)
            }
            MusicRecognitionCache => json(self.music_recognition_cache()?),
            DeleteMusicRecognitionCache { key } => json(self.delete_music_recognition_cache(&key)?),
            ClearMusicRecognitionCache => json(self.clear_music_recognition_cache()?),
            MusicLibrary { page } => json(self.music_library(page)?),
            MusicLibraryGroups { page } => json(self.music_library_groups(page)?),
            ScanMusicLibrary { root } => json(self.scan_music_library(&root).await?),
            SetMusicLibraryWatching {
                enabled,
                recognize,
                organize,
            } => json(self.save_music_library_watch_options(enabled, recognize, organize)?),
            MusicSearch { query, page } => json(self.music_search(&query, page).await?),
            LookupMusicLyrics { query } => json(self.lookup_music_lyrics(query).await?),
            ScrapeMusicLyrics { request } => json(self.scrape_music_lyrics(request).await?),
            ScrapeMusicLibraryLyricsBatch { file_ids, policy } => json(
                self.scrape_music_library_lyrics_batch(file_ids, policy)
                    .await?,
            ),
            MusicExplore { request } => json(self.music_explore(request).await?),
            MusicRecordings { query, page } => json(self.music_recordings(&query, page).await?),
            MusicRecording { id } => json(self.music_recording(&id).await?),
            MusicRecordingReleases { id, page } => {
                json(self.music_recording_releases(&id, page).await?)
            }
            MusicAlbum { id } => json(self.music_album(&id).await?),
            MusicArtist { id } => json(self.music_artist(&id).await?),
            MusicAlbumEdition { id, release_id } => {
                json(self.music_album_edition(&id, &release_id).await?)
            }
            MusicAlbumReleases { id, page } => json(self.music_album_releases(&id, page).await?),
            MusicArtistAlbums {
                id,
                page,
                album_type,
            } => json(self.music_artist_albums(&id, page, album_type).await?),
            SaveMusicArtistSubscriptions { request } => {
                json(self.save_music_artist_subscriptions(request).await?)
            }
            ExportSubscriptions => json(self.export_subscriptions()?),
            PreviewSubscriptionImport { payload } => {
                json(self.preview_subscription_import(&payload)?)
            }
            ImportSubscriptions { payload } => json(self.import_subscriptions(&payload)?),
            DatabaseBackupState => json(self.database_backup_state()?),
            SaveDatabaseBackupPolicy { policy, revision } => {
                json(self.save_database_backup_policy(policy, &revision)?)
            }
            DatabaseBackups { page } => json(self.database_backups(page).await?),
            StartDatabaseBackup => json(self.start_database_backup()?),
            VerifyDatabaseBackup { name } => json(self.verify_database_backup(&name).await?),
            DeleteDatabaseBackup { name, confirmed } => {
                json(self.delete_database_backup(&name, confirmed).await?)
            }
            ExportProfile => json(self.export_profile()?),
            PreviewProfileImport { payload } => json(self.preview_profile_import(&payload)?),
            ImportProfile {
                payload,
                revision,
                confirmed,
            } => json(self.import_profile(&payload, &revision, confirmed)?),
            SearchSubtitles {
                query,
                language,
                page,
            } => json(
                self.search_subtitles(&query, language.as_deref(), page)
                    .await?,
            ),
            DownloadSubtitle { file_id } => json(self.download_subtitle(file_id).await?),
            SaveLibrarySubtitle {
                item_id,
                source,
                language,
            } => json(
                self.save_library_subtitle(item_id, source, language)
                    .await?,
            ),
            SaveRemoteLibrarySubtitle {
                file,
                source,
                language,
            } => json(
                self.save_remote_library_subtitle(file, source, language)
                    .await?,
            ),
            SearchSiteSubtitles {
                site_id,
                revision,
                query,
                page,
            } => json(
                self.search_site_subtitles(site_id, revision, &query, page)
                    .await?,
            ),
            DownloadSiteSubtitle {
                site_id,
                revision,
                file_id,
                file_name,
            } => json(
                self.download_site_subtitle(site_id, revision, file_id, &file_name)
                    .await?,
            ),
            ReleaseSubtitles { release_id } => json(self.release_subtitles(&release_id).await?),
            DownloadReleaseSubtitle {
                release_id,
                file_id,
            } => json(self.download_release_subtitle(&release_id, file_id).await?),
            StartSiteRss { site_id } => json(self.start_site_rss(&site_id)?),
            SiteStatistics { site_id } => json(self.site_statistics(site_id.as_deref())?),
            StartSiteStatistics { site_ids } => json(self.start_site_statistics(site_ids)?),
            SiteStatisticsPolicy => json(self.site_statistics_policy()?),
            SaveSiteStatisticsPolicy { policy } => json(self.save_site_statistics_policy(policy)?),
            SiteRssReview { job_id } => json(self.site_rss_review(&job_id)?),
            SaveSiteRss {
                preview_id,
                options,
            } => json(self.save_site_rss(&preview_id, options)?),
            DiscardSiteRss { preview_id } => json(self.discard_site_rss(&preview_id)?),
            Cookiecloud => json(self.cookiecloud()?),
            SaveCookiecloud {
                config,
                credentials,
            } => json(self.save_cookiecloud(config, credentials)?),
            StartCookiecloudPreview => json(self.start_cookiecloud_preview()?),
            CookiecloudReview { job_id } => json(self.cookiecloud_review(&job_id)?),
            ApplyCookiecloudPreview {
                preview_id,
                site_ids,
            } => json(self.apply_cookiecloud_preview(&preview_id, site_ids)?),
            DiscardCookiecloudPreview { preview_id } => {
                json(self.discard_cookiecloud_preview(&preview_id)?)
            }
            McpClients => json(self.mcp_clients()?),
            SaveMcpClient {
                config,
                credentials,
            } => json(self.save_mcp_client(config, credentials)?),
            DeleteMcpClient { id, revision } => {
                self.delete_mcp_client(&id, &revision)?;
                json(())
            }
            DiscoverMcpClient { id, revision } => {
                json(self.discover_mcp_client(&id, &revision).await?)
            }
            McpClientTools => json(self.mcp_client_tools()?),
            ModelProviders => json(self.model_providers()?),
            SaveModelProvider { config, credential } => {
                json(self.save_model_provider(config, credential)?)
            }
            DeleteModelProvider { id, revision } => {
                self.delete_model_provider(&id, &revision)?;
                json(())
            }
            ModelCatalog { id } => json(self.model_catalog(&id).await?),
            TestModelProvider { id } => json(self.test_model_provider(&id).await?),
            AgentSessions { page } => json(self.agent_sessions(page)?),
            AgentSession { id } => json(self.agent_session(&id)?),
            SetAgentProvider {
                id,
                revision,
                provider_id,
            } => json(self.set_agent_provider(&id, &revision, &provider_id)?),
            CreateAgentSession {
                provider_id,
                title,
                tools,
            } => json(self.create_agent_session(&provider_id, &title, tools)?),
            RenameAgentSession {
                id,
                revision,
                title,
            } => json(self.rename_agent_session(&id, &revision, &title)?),
            DeleteAgentSession { id, revision } => {
                self.delete_agent_session(&id, &revision)?;
                json(())
            }
            SendAgentMessage {
                id,
                revision,
                prompt,
            } => json(self.send_agent_message(&id, &revision, &prompt)?),
            TranscribeAgentAudio {
                provider_id,
                audio,
                model,
                language,
            } => json(
                self.transcribe_agent_audio(
                    &provider_id,
                    &audio,
                    model.as_deref(),
                    language.as_deref(),
                )
                .await?,
            ),
            SpeakAgentMessage {
                session_id,
                message_id,
                model,
                voice,
            } => json(
                self.speak_agent_message(
                    &session_id,
                    &message_id,
                    model.as_deref(),
                    voice.as_deref(),
                )
                .await?,
            ),
            ReviewAgentTool {
                id,
                revision,
                call_id,
                allow,
            } => json(self.review_agent_tool(&id, &revision, &call_id, allow)?),
            StopAgentSession { id, revision } => json(self.stop_agent_session(&id, &revision)?),
            McpState => json(self.mcp_state()?),
            SaveMcpConfig { config } => json(self.save_mcp_config(config).await?),
            TestMcpServer => json(self.test_mcp_server().await?),
            ServiceTools => json(crate::tools::catalog()),
            ServiceToolHistory => json(self.service_tool_history()?),
            CallServiceTool { .. } => Err(AppError::new(
                "internal",
                "Service tools must enter through the public command dispatcher.",
            )),
            MediaServerConnections => json(self.media_server_connections()?),
            SaveMediaServerConnection { config, token } => {
                json(self.save_media_server_connection(config, token)?)
            }
            DeleteMediaServerConnection { id, revision } => {
                json(self.delete_media_server_connection(&id, &revision)?)
            }
            TestMediaServerConnection { id } => json(self.test_media_server_connection(&id).await?),
            MediaServerLibraries { id } => json(self.media_server_libraries(&id).await?),
            ServerLibraryStatusOn { server_id } => {
                json(self.server_library_status_on(server_id.as_deref())?)
            }
            SyncServerLibraryOn { server_id } => {
                json(self.start_server_library_sync_on(server_id.as_deref())?)
            }
            RefreshServerLibraryOn {
                server_id,
                library_id,
            } => {
                if let Some(library_id) = library_id {
                    json(
                        self.refresh_selected_server_library(&server_id, &library_id)
                            .await?,
                    )
                } else {
                    json(self.refresh_server_library_on(&server_id).await?)
                }
            }
            ServerMediaAvailability { request } => {
                let (snapshots, _) = self.check_server_media_availability(request).await?;
                json(snapshots)
            }
            ServerMediaPlaybackLink { request } => {
                json(self.server_media_playback_link(request).await?)
            }
            ServerMediaArtwork { request } => json(self.server_media_artwork(request).await?),
            ServerContinueWatching { request } => {
                json(self.server_continue_watching(request).await?)
            }
            ServerRecentlyAdded { request } => json(self.server_recently_added(request).await?),
            ServerPlaybackForUser {
                request,
                username,
                latest,
            } => json(
                self.server_playback_for_user(request, &username, latest)
                    .await?,
            ),
            ServerMediaCounts { server_id } => {
                json(self.server_media_counts(server_id.as_deref()).await?)
            }
            DownloaderConnections => json(self.downloader_connections()?),
            DownloadDestination {
                release_id,
                downloader_id,
                download_directory,
            } => json(self.download_destination(
                &release_id,
                downloader_id.as_deref(),
                download_directory.as_deref(),
            )?),
            SubmitReviewed {
                release_id,
                media,
                download_directory,
                category_id,
                downloader_id,
                destination_fingerprint,
            } => json(
                self.submit_reviewed_on(
                    &release_id,
                    media,
                    download_directory,
                    category_id,
                    downloader_id.as_deref(),
                    &destination_fingerprint,
                )
                .await?,
            ),
            SaveDownloaderConnection { config, password } => {
                json(self.save_downloader_connection(config, password)?)
            }
            DeleteDownloaderConnection { id, revision } => {
                json(self.delete_downloader_connection(&id, &revision)?)
            }
            SetDefaultDownloader { id } => json(self.set_default_downloader(id.as_deref())?),
            TestDownloaderConnection { id } => json(self.test_downloader_connection(&id).await?),
            DownloadsOn { downloader_id } => {
                json(self.downloads_on(downloader_id.as_deref()).await?)
            }
            ControlDownloadOn {
                hash,
                action,
                downloader_id,
            } => json(
                self.control_download_on(&hash, &action, downloader_id.as_deref())
                    .await?,
            ),
            BatchControlDownloads {
                hashes,
                action,
                downloader_id,
            } => json(
                self.batch_control_downloads(&hashes, &action, downloader_id.as_deref())
                    .await?,
            ),
            ControlDownloadQueue {
                hash,
                action,
                downloader_id,
            } => json(
                self.control_download_queue(&hash, action, downloader_id.as_deref())
                    .await?,
            ),
            PreviewDownloadRemovalOn {
                hash,
                downloader_id,
            } => json(
                self.preview_download_removal_on(&hash, downloader_id.as_deref())
                    .await?,
            ),
            PreviewOrganizationOn {
                hash,
                media,
                downloader_id,
                minimum_size_mib,
            } => json(
                self.preview_download_organization(
                    &hash,
                    Some(media),
                    downloader_id.as_deref(),
                    minimum_size_mib.unwrap_or_default(),
                    None,
                )
                .await?,
            ),
            SubmitOn {
                release_id,
                media,
                download_directory,
                category_id,
                downloader_id,
            } => json(
                self.submit_on(
                    &release_id,
                    media,
                    download_directory,
                    category_id,
                    downloader_id.as_deref(),
                )
                .await?,
            ),
            GetSettings => json(self.settings()?),
            ClassificationLibrary => json(self.classification_library()?),
            DefaultClassificationPolicy => json(crate::classification::presets::builtin()),
            AnalyzeClassificationImpact { request } => {
                json(self.analyze_classification_impact(request).await?)
            }
            PreviewLibraryClassification {
                requests,
                fetch_metadata,
            } => json(
                self.preview_library_classification(requests, fetch_metadata)
                    .await?,
            ),
            ExecuteLibraryClassification { plan_id, item_ids } => json(
                self.execute_library_classification(plan_id, item_ids)
                    .await?,
            ),
            LibraryClassificationPlans => json(self.library_classification_plans()?),
            LibraryClassificationHistory => json(self.library_classification_history()?),
            DiscardLibraryClassification { plan_id } => {
                json(self.discard_library_classification(&plan_id)?)
            }
            SaveClassificationPolicy { policy } => {
                let engine = self.clone();
                json(blocking(move || engine.save_classification_policy(policy)).await?)
            }
            PreviewClassification { request } => json(self.preview_classification(&request).await?),
            SaveSettings { settings } => {
                let engine = self.clone();
                json(blocking(move || engine.save_settings(settings)).await?)
            }
            SetSecret { key, value } => json(self.set_secret(&key, &value)?),
            SecretStatus => json(self.secret_status()),
            PreviewReleaseFilter { request } => json(crate::filters::preview(&request)?),
            ReleaseRuleLibrary => json(self.release_rule_library()?),
            SaveReleaseRuleCatalog { catalog } => json(self.save_release_rule_catalog(catalog)?),
            PreviewReleaseRules { request } => json(crate::filters::rules::preview(&request)?),
            TestConnection { provider } => json(self.test_connection(&provider).await?),
            Discover {
                query,
                kind,
                provider,
            } => json(self.discover_on(&query, &kind, provider).await?),
            Browse { request } => json(self.browse_catalog(&request).await?),
            Genres { kind } => {
                use crate::providers::CatalogProvider;
                json(
                    self.tmdb()?
                        .genres(&kind, &self.settings()?.language)
                        .await?,
                )
            }
            CatalogOptions { kind, region } => {
                use crate::providers::CatalogProvider;
                crate::catalog::options::validate_options(&kind, region.as_deref())?;
                json(
                    self.tmdb()?
                        .catalog_options(&kind, region.as_deref(), &self.settings()?.language)
                        .await?,
                )
            }
            CatalogKeywords { query, page } => {
                use crate::providers::CatalogProvider;
                crate::catalog::options::validate_keywords(&query, page)?;
                json(
                    self.tmdb()?
                        .catalog_keywords(&query, page, &self.settings()?.language)
                        .await?,
                )
            }
            PersonDetails { id, provider } => {
                crate::catalog::people::validate_id(id)?;
                let language = self.settings()?.language;
                json(match provider.unwrap_or_default() {
                    MetadataProviderKind::Tmdb => {
                        use crate::providers::CatalogProvider;
                        self.tmdb()?.person(id, &language).await?
                    }
                    MetadataProviderKind::Douban => self.douban()?.person_details(id).await?,
                    MetadataProviderKind::Bangumi => self.bangumi()?.person_details(id).await?,
                    MetadataProviderKind::AniList => self.anilist()?.person_details(id).await?,
                    _ => {
                        return Err(crate::AppError::new(
                            "metadata_unsupported",
                            "Person details are available for TMDB, Douban, Bangumi and AniList.",
                        ));
                    }
                })
            }
            SearchPeople { query, page } => {
                use crate::providers::CatalogProvider;
                crate::catalog::people::validate_search(&query, page)?;
                let settings = self.settings()?;
                let language = settings.language.clone();
                json(match settings.metadata_provider {
                    crate::models::MetadataProviderKind::Tmdb => {
                        self.tmdb()?.search_people(&query, page, &language).await?
                    }
                    crate::models::MetadataProviderKind::Douban => {
                        self.douban()?
                            .search_people(&query, page, &language)
                            .await?
                    }
                    crate::models::MetadataProviderKind::Bangumi => {
                        self.bangumi()?
                            .search_people(&query, page, &language)
                            .await?
                    }
                    crate::models::MetadataProviderKind::AniList => {
                        self.anilist()?.search_people(&query, page).await?
                    }
                    _ => {
                        return Err(crate::AppError::new(
                            "metadata_unsupported",
                            "Person search is available for TMDB, Douban, Bangumi and AniList. Select one of those providers in Settings.",
                        ));
                    }
                })
            }
            SearchCollections { query, page } => {
                use crate::providers::CatalogProvider;
                crate::catalog::collections::validate_search(&query, page)?;
                json(
                    self.tmdb()?
                        .search_collections(&query, page, &self.settings()?.language)
                        .await?,
                )
            }
            CollectionDetails { id } => {
                use crate::providers::CatalogProvider;
                crate::catalog::collections::validate_id(id)?;
                json(
                    self.tmdb()?
                        .collection(id, &self.settings()?.language)
                        .await?,
                )
            }
            SubscribeCollection { id, movie_ids } => {
                json(self.subscribe_collection(id, movie_ids).await?)
            }
            DoubanComments {
                id,
                kind,
                reviews,
                page,
            } => {
                if id == 0 || !matches!(kind.as_str(), "movie" | "tv") || !(1..=500).contains(&page)
                {
                    return Err(crate::AppError::new(
                        "browse_request",
                        "Choose a Douban title and a page from 1 to 500.",
                    ));
                }
                json(
                    self.douban()?
                        .comment_page(id, &kind, reviews, page)
                        .await?,
                )
            }
            MediaEpisodeGroups { id, provider } => {
                json(self.media_episode_groups(id, provider).await?)
            }
            MediaEpisodeGroup {
                id,
                group_id,
                provider,
            } => json(self.media_episode_group(id, &group_id, provider).await?),
            MediaSeason {
                id,
                season,
                provider,
            } => {
                let (provider, language) =
                    self.metadata_provider_snapshot(Some(provider.unwrap_or_default()))?;
                json(provider.season(id, season, &language).await?)
            }
            Search { query } => json(self.search(&query).await?),
            SearchResources { query } => json(self.search_resources(&query).await?),
            SearchResourcesWithQuery {
                query,
                site_ids,
                include_prowlarr,
                page,
            } => json(
                self.search_resources_at(
                    &query,
                    site_ids.as_deref(),
                    include_prowlarr.unwrap_or(true),
                    page,
                )
                .await?,
            ),
            SearchResourcesProgressively {
                query,
                site_ids,
                include_prowlarr,
                page,
                request_id,
            } => {
                let request_id = uuid::Uuid::parse_str(&request_id).map_err(|_| {
                    AppError::new("validation", "Use a UUID for the search request ID.")
                })?;
                json(
                    self.search_resources_with_progress(
                        &query,
                        site_ids.as_deref(),
                        include_prowlarr.unwrap_or(true),
                        page,
                        Some(request_id),
                    )
                    .await?,
                )
            }
            Sites => json(self.sites()?),
            SiteSearchBudgets => json(self.site_search_budgets()?),
            SaveSite { config, credential } => json(self.save_site(config, credential.as_deref())?),
            SaveSiteCookie {
                id,
                revision,
                cookie,
                user_agent,
            } => {
                let engine = self.clone();
                json(
                    blocking(move || {
                        engine.save_site_cookie(&id, &revision, &cookie, user_agent.as_deref())
                    })
                    .await?,
                )
            }
            DeleteSite { id } => json(self.delete_site(&id)?),
            TestSite { id } => json(self.test_site(&id).await?),
            Submit {
                category_id,
                release_id,
                media,
                download_directory,
            } => json(
                self.submit_classified(&release_id, media, download_directory, category_id)
                    .await?,
            ),
            Downloads => json(self.downloads().await?),
            DownloadHistory => json(self.visible_download_history()?),
            RemoveDownloadHistory { task_id, confirmed } => {
                json(self.remove_download_history(&task_id, confirmed)?)
            }
            ReconcileDownloads => json(self.reconcile_downloads().await?),
            BindDownload { task_id, hash } => json(self.bind_download(&task_id, &hash).await?),
            AllowDownloadRetry {
                task_id,
                confirmed_absent,
            } => json(
                self.allow_download_retry(&task_id, confirmed_absent)
                    .await?,
            ),
            ControlDownload { hash, action } => json(self.control_download(&hash, &action).await?),
            SourceDirectories { downloader_id } => {
                json(self.source_directories(downloader_id.as_deref())?)
            }
            SaveSourceDirectories {
                downloader_id,
                policy,
            } => json(self.save_source_directories(downloader_id.as_deref(), policy)?),
            PreviewSourceOrganization { request } => {
                json(self.preview_source_organization(request).await?)
            }
            TorrentSettings { .. }
            | PreviewTorrentSettings { .. }
            | ConfirmTorrentSettings { .. }
            | CheckTorrentSettings { .. } => unreachable!("handled by Engine::execute"),
            DiscardTorrentSettings { review_id } => {
                json(self.discard_torrent_settings(&review_id)?)
            }
            TorrentSettingsHistory { page } => json(self.torrent_settings_history(page)?),
            TorrentContent {
                hash,
                downloader_id,
            } => json(
                self.torrent_content(&hash, downloader_id.as_deref())
                    .await?,
            ),
            SetTorrentContent {
                hash,
                revision,
                wanted,
                confirmed,
                downloader_id,
            } => json(
                self.set_torrent_content(
                    &hash,
                    &revision,
                    &wanted,
                    confirmed,
                    downloader_id.as_deref(),
                )
                .await?,
            ),
            PreviewDownloadRemoval { hash } => json(self.preview_download_removal(&hash).await?),
            ConfirmDownloadRemoval {
                preview_id,
                delete_files,
                confirmed,
                confirmed_files,
            } => json(
                self.confirm_download_removal(
                    &preview_id,
                    delete_files,
                    confirmed,
                    confirmed_files,
                )
                .await?,
            ),
            PreviewDownloadRemovalBatch {
                hashes,
                downloader_id,
            } => json(
                self.preview_download_removal_batch(&hashes, downloader_id.as_deref())
                    .await?,
            ),
            ConfirmDownloadRemovalBatch {
                preview_id,
                delete_files,
                confirmed,
                confirmed_files,
            } => json(
                self.confirm_download_removal_batch(
                    &preview_id,
                    delete_files,
                    confirmed,
                    confirmed_files,
                )
                .await?,
            ),
            DiscardDownloadRemoval { preview_id } => {
                json(self.discard_download_removal(&preview_id)?)
            }
            DownloadRemovals { page } => json(self.download_removals(page)?),
            CheckDownloadRemoval { id } => json(self.check_download_removal(&id).await?),
            Dashboard => json(self.dashboard()?),
            FindTmdbIdentity { media } => json(self.find_tmdb_identity(&media).await?),
            PrepareDownloadLink { link, title } => json(self.prepare_download_link(&link, &title)?),
            SubmitArtistCollection {
                artist_id,
                release_id,
                download_directory,
                downloader_id,
                destination_fingerprint,
            } => json(
                self.submit_artist_collection(
                    &artist_id,
                    &release_id,
                    download_directory.as_deref(),
                    downloader_id.as_deref(),
                    &destination_fingerprint,
                )
                .await?,
            ),
            CommunitySubscriptions {
                query,
                page,
                filters,
            } => json(
                self.community_subscriptions(&query, page, filters.unwrap_or_default())
                    .await?,
            ),
            CommunitySubscriptionDraft { template } => {
                json(self.community_subscription_draft(template).await?)
            }
            SaveCommunitySubscription {
                share_id,
                subscription,
            } => json(
                self.save_community_subscription(share_id, *subscription)
                    .await?,
            ),
            WithdrawCommunitySubscription { id } => {
                json(self.withdraw_community_subscription(id).await?)
            }
            FollowCommunityAuthor {
                author_id,
                following,
            } => json(self.follow_community_author(&author_id, following)?),
            RefreshFollowedCommunitySubscriptions => {
                json(self.refresh_followed_community_subscriptions().await?)
            }
            PublishCommunitySubscription {
                id,
                revision,
                title,
                comment,
                author,
            } => json(
                self.publish_community_subscription(&id, &revision, &title, &comment, &author)
                    .await?,
            ),
            SystemSummary => json(blocking(crate::dashboard::summary).await?),
            SystemActivity => json(blocking(crate::dashboard::activity).await?),
            SystemProcesses => json(blocking(crate::dashboard::processes).await?),
            DownloaderStatistics => json(self.downloader_statistics().await?),
            Jobs => json(self.db.list::<Job>("jobs")?),
            CancelJob { id } => json(self.cancel_job(&id)?),
            Subscriptions => json(self.subscriptions()?),
            SubscriptionOrder => json(self.subscription_order()?),
            SaveSubscriptionOrder { revision, ids } => {
                json(self.save_subscription_order(&revision, ids)?)
            }
            SubscriptionProgress => json(self.subscription_progress().await?),
            SubscriptionFiles { id } => {
                let subscription = self
                    .db
                    .get::<Subscription>("subscriptions", &id)?
                    .ok_or_else(|| AppError::new("not_found", "Subscription not found."))?;
                json(self.subscription_files(&subscription).await?)
            }
            SubscriptionActivity {
                id,
                history,
                before,
            } => {
                let engine = self.clone();
                json(
                    blocking(move || engine.subscription_activity(&id, history, before.as_deref()))
                        .await?,
                )
            }
            SubscriptionSearchLog { id } => {
                let engine = self.clone();
                json(blocking(move || engine.subscription_search_log(&id)).await?)
            }
            SubscriptionHistory { request } => json(self.subscription_history(&request)?),
            CompleteSubscription {
                id,
                revision,
                basis,
            } => json(self.complete_subscription(&id, &revision, basis).await?),
            RestoreSubscriptionHistory { id } => json(self.restore_subscription_history(&id)?),
            DeleteSubscriptionHistory { id } => json(self.delete_subscription_history(&id)?),
            ReconcileSubscriptionCompletions => {
                json(self.reconcile_subscription_completions().await?)
            }
            SubscriptionCalendar { request } => json(self.subscription_calendar(&request).await?),
            RefreshSubscriptionCalendar { id } => json(self.start_calendar_refresh(id.as_deref())?),
            RefreshSubscriptionMetadata { id } => {
                json(self.refresh_subscription_metadata(&id).await?)
            }
            SaveSubscription { subscription } => json(self.save_subscription(*subscription)?),
            SetSubscriptionsEnabled { revisions, enabled } => {
                json(self.set_subscriptions_enabled(&revisions, enabled)?)
            }
            DeleteSubscription { id } => json(self.delete_subscription(&id)?),
            DeleteSubscriptions { revisions } => json(self.delete_subscriptions(&revisions)?),
            RunSubscriptions => json(self.run_subscriptions(true).await?),
            RefreshSubscriptions { kind } => {
                json(self.start_subscription_refresh(kind.map(SubscriptionRefreshKind::as_str))?)
            }
            StartSubscriptionSearch { id } => json(self.start_subscription_search(&id)?),
            SubscriptionSearchBatches { limit } => json(self.subscription_search_batches(limit)?),
            CancelSubscriptionSearchBatch { id } => {
                json(self.cancel_subscription_search_batch(&id)?)
            }
            Acquisitions => json(self.acquisitions()?),
            ResolveAcquisition {
                id,
                accepted,
                scope,
            } => json(self.resolve_acquisition_with_scope(&id, accepted, scope)?),
            RssFeeds => json(self.rss_feeds()?),
            SaveRssFeed { feed, url, auth } => {
                json(self.save_rss_feed_with_auth(feed, url.as_deref(), auth.as_ref())?)
            }
            DeleteRssFeed { id } => json(self.delete_rss_feed(&id)?),
            RunRss => json(self.run_rss(true).await?),
            Recognize { name } => json(self.recognition_words(&[])?.recognize(&name)?),
            PreviewRecognition { request } => {
                let engine = self.clone();
                json(
                    tokio::task::spawn_blocking(move || engine.preview_recognition(&request))
                        .await
                        .map_err(|_| {
                            AppError::new("internal", "Recognition preview task failed.")
                        })??,
                )
            }
            PreviewOrganization {
                hash,
                media,
                minimum_size_mib,
            } => json(
                self.preview_download_organization(
                    &hash,
                    Some(media),
                    None,
                    minimum_size_mib.unwrap_or_default(),
                    None,
                )
                .await?,
            ),
            PreviewNaming { request } => {
                let words = self.recognition_words(&[])?;
                let customization = self.naming_customization_matcher()?;
                let policy = self.classification_library()?.state.policy;
                let classification = if policy.enabled {
                    Some(crate::classification::evaluate(&policy, &request.media, None)?.snapshot)
                } else {
                    None
                };
                json(
                    tokio::task::spawn_blocking(move || {
                        crate::naming::preview_classified(
                            &request,
                            &words,
                            classification.as_ref(),
                            &customization,
                        )
                    })
                    .await
                    .map_err(|_| AppError::new("internal", "Naming preview task failed."))??,
                )
            }
            ExecuteOrganization { plan_id } => json(self.execute_organization(&plan_id).await?),
            PostprocessTasks => json(self.postprocess_tasks()?),
            PostprocessDetail { id } => json(self.postprocess_detail(&id)?),
            RunPostprocessing => json(self.schedule_postprocessing()?),
            RetryPostprocess { id, rebuild } => {
                self.retry_postprocess(&id, rebuild)?;
                json(self.schedule_postprocessing()?)
            }
            SkipPostprocess { id } => json(self.skip_postprocess(&id)?),
            Library => json(self.db.list::<LibraryItem>("library")?),
            OrganizationHistory { query, day, page } => {
                json(self.organization_history(query.as_deref(), day.as_deref(), page)?)
            }
            OrganizationHistorySources { ids } => {
                json(self.organization_history_sources(&ids).await?)
            }
            RemoveOrganizationHistory { ids, confirmed } => {
                let engine = self.clone();
                json(
                    crate::db::run_blocking(move || {
                        engine.remove_organization_history(&ids, confirmed)
                    })
                    .await?,
                )
            }
            LibraryInventory => json(self.library_inventory()?),
            MediaDetails { id, kind, provider } => {
                let (provider, language) =
                    self.metadata_provider_snapshot(Some(provider.unwrap_or_default()))?;
                let details = provider.rich_details(id, &kind, &language).await?;
                json(details)
            }
            PreviewScrape { item_id, options } => {
                json(self.preview_scrape(&item_id, options).await?)
            }
            ExecuteScrape { plan_id } => json(self.execute_scrape(&plan_id).await?),
            ScrapePlans => json(self.scrape_plans()?),
            DiscardScrapePlan { plan_id } => json(self.discard_scrape_plan(&plan_id)?),
            ScrapeHistory => json(self.db.list::<ScrapeResult>("scrape_history")?),
            PreviewScrapeBatch {
                requests,
                nfo,
                artwork,
            } => json(self.preview_scrape_batch(requests, nfo, artwork).await?),
            ExecuteScrapeBatch { batch_id, item_ids } => {
                json(self.execute_scrape_batch(&batch_id, item_ids).await?)
            }
            ScrapeBatches => json(self.scrape_batches()?),
            ScrapeBatchHistory => json(self.scrape_batch_history()?),
            DiscardScrapeBatch { batch_id } => json(self.discard_scrape_batch(&batch_id)?),
            ScanLibrary => json(self.scan_library().await?),
            RemoteLibraryInventory { root_id } => json(self.remote_library_inventory(&root_id)?),
            ScanRemoteLibrary { root_id } => json(self.scan_remote_library(&root_id).await?),
            ScrapeRemoteLibraryFile { file } => {
                self.scrape_remote_library_file(file).await?;
                json(())
            }
            RemoteLibraryWatch { root_id } => json(self.remote_library_watch_enabled(&root_id)?),
            SetRemoteLibraryWatch { root_id, enabled } => {
                json(self.set_remote_library_watch(&root_id, enabled)?)
            }
            IdentifyRemoteLibraryFile { file, media } => json(
                self.identify_remote_library_file(&file, media.map(|media| *media))
                    .await?,
            ),
            PreviewNfoImport { file_ids } => json(self.preview_nfo_import(file_ids).await?),
            ExecuteNfoImport { plan_id, file_ids } => {
                json(self.execute_nfo_import(plan_id, file_ids).await?)
            }
            NfoImportPlans => json(self.nfo_import_plans()?),
            NfoImportHistory => json(self.nfo_import_history()?),
            DiscardNfoImport { plan_id } => json(self.discard_nfo_import(&plan_id)?),
            IdentifyLibraryFile {
                file_id,
                media_id,
                kind,
                season,
                episodes,
            } => json(
                self.identify_library_file(&file_id, media_id, &kind, season, episodes)
                    .await?,
            ),
            PreviewLibraryMatches { requests } => {
                json(self.preview_library_matches(requests).await?)
            }
            ExecuteLibraryMatches {
                plan_id,
                selections,
            } => json(self.execute_library_matches(plan_id, selections).await?),
            LibraryMatchPlans => json(self.library_match_plans()?),
            LibraryMatchHistory => json(self.library_match_history()?),
            DiscardLibraryMatches { plan_id } => json(self.discard_library_matches(&plan_id)?),
            RefreshLibrary => json(self.refresh_library().await?),
            ServerLibraryStatus => json(self.server_library_status()?),
            ServerLibraryItems { request } => json(self.server_library_items(request)?),
            SyncServerLibrary => json(self.start_server_library_sync()?),
            Notifications => json(self.notifications()?),
            ClearNotificationInbox => json(self.clear_notification_inbox()?),
            NotificationChannels => json(self.notification_channels()?),
            TelegramStatus => json(self.telegram_status()?),
            SaveTelegramConfig { config } => json(self.save_telegram_config(config)?),
            TestTelegramConnection => json(self.test_telegram_connection().await?),
            TelegramHistory { page } => json(self.telegram_history(page)?),
            SaveNotificationChannel { config, credential } => {
                json(self.save_notification_channel(config, credential)?)
            }
            DeleteNotificationChannel { id } => json(self.delete_notification_channel(&id)?),
            TestNotificationChannel { id } => json(self.test_notification_channel(&id)?),
            NotificationDeliveries { page } => json(self.notification_deliveries(page)?),
            RetryNotificationDelivery { id, confirmed } => {
                json(self.retry_notification_delivery(&id, confirmed)?)
            }
            CancelNotificationDelivery { id } => json(self.cancel_notification_delivery(&id)?),
            ProcessNotificationQueue => json(self.process_notification_queue().await?),
            Webhooks => json(self.webhooks()?),
            MediaServerCallbacks => json(self.media_server_callbacks()?),
            SaveMediaServerCallbacks { config, token } => {
                json(self.save_media_server_callbacks(config, token).await?)
            }
            RotateMediaServerCallbackToken { revision } => {
                json(self.rotate_media_server_callback_token(&revision).await?)
            }
            MediaServerCallbackReceipts { page } => {
                json(self.media_server_callback_receipts(page)?)
            }
            WebhookReceipts { id, page } => json(self.webhook_receipts(&id, page)?),
            SaveWebhook { config, token } => json(self.save_webhook(config, token)?),
            RotateWebhookToken { id, revision } => json(self.rotate_webhook_token(&id, &revision)?),
            DeleteWebhook { id, revision } => json(self.delete_webhook(&id, &revision)?),
            Workflows => json(self.workflows()?),
            ExportWorkflows => json(self.export_workflows()?),
            CommunityWorkflows { query, page } => {
                json(self.community_workflows(&query, page).await?)
            }
            PublishCommunityWorkflow {
                id,
                revision,
                title,
                comment,
                author,
            } => json(
                self.publish_community_workflow(&id, revision, &title, &comment, &author)
                    .await?,
            ),
            WithdrawCommunityWorkflow { id } => json(self.withdraw_community_workflow(id).await?),
            PreviewWorkflowImport { payload } => json(self.preview_workflow_import(&payload)?),
            ImportWorkflows { payload } => json(self.import_workflow_share(&payload)?),
            SaveWorkflow { workflow } => json(self.save_workflow(workflow)?),
            DeleteWorkflow { id } => json(self.delete_workflow(&id)?),
            RunWorkflow { id } => json(self.run_workflow(&id).await?),
            StartWorkflow { id } => json(self.start_workflow(&id)?),
            WorkflowRuns { workflow_id, page } => {
                json(self.workflow_run_page(workflow_id.as_deref(), page)?)
            }
            WorkflowRun { id } => json(
                self.db
                    .get::<crate::models::WorkflowRun>("workflow_runs", &id)?
                    .ok_or_else(|| AppError::new("not_found", "Workflow run not found."))?,
            ),
            WorkflowRuntime => json(self.workflow_runtime()?),
            ResumeWorkflow { id, decisions } => json(self.resume_workflow(&id, decisions)?),
            AbandonWorkflow { id } => json(self.abandon_workflow(&id)?),
            Plugins => json(self.plugins()?),
            PluginCatalog => json(self.plugin_catalog()?),
            PluginEventHistory { plugin_id, page } => {
                json(self.plugin_event_history(plugin_id, page)?)
            }
            ProcessPluginEvents => json(self.process_plugin_events().await?),
            ResolvePluginEvent {
                id,
                revision,
                resolution,
                confirmed,
            } => json(
                self.resolve_plugin_event(&id, &revision, resolution, confirmed)
                    .await?,
            ),
            PluginConfiguration { id } => json(self.plugin_configuration(&id).await?),
            PluginUi { id, view, key } => json(self.plugin_ui_keyed(&id, view, &key).await?),
            ListPluginDashboards { id } => json(self.plugin_dashboard_meta(&id).await?),
            PluginSidebarNav { id } => json(self.plugin_sidebar_nav(&id).await?),
            PluginSidebarEntries => json(self.plugin_sidebar_entries().await?),
            SavePluginUi { update } => json(self.save_plugin_ui(update).await?),
            InvokePluginApi { request } => json(self.invoke_plugin_api(request).await?),
            SavePluginConfiguration { configuration } => {
                json(self.save_plugin_configuration(configuration).await?)
            }
            ResetPluginConfiguration {
                id,
                installation_revision,
                revision,
            } => json(
                self.reset_plugin_configuration(&id, &installation_revision, &revision)
                    .await?,
            ),
            PreviewPlugin { source } => json(self.preview_plugin(source).await?),
            InstallPlugin { token } => json(self.install_plugin(&token).await?),
            DiscardPluginPreview { token } => json(self.discard_plugin_preview(&token).await?),
            SetPluginEnabled {
                id,
                revision,
                enabled,
            } => json(self.set_plugin_enabled(&id, &revision, enabled).await?),
            UninstallPlugin { id, revision } => json(self.uninstall_plugin(&id, &revision).await?),
            InvokePlugin { id, method, params } => {
                json(self.invoke_plugin(&id, &method, params).await?)
            }
        }
    }
}
