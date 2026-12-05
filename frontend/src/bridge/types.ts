export type ConnectionPhase = 'idle' | 'connecting' | 'connected' | 'reconnecting' | 'error';

export type ConversationRef =
  | { kind: 'room'; id: string; title: string; mls?: boolean }
  | { kind: 'group'; id: string; title: string; mls?: boolean }
  | { kind: 'dm'; id: string; title: string; userCode: string; mls?: boolean; selfDevice?: boolean; isBot?: boolean; botType?: string };

export type GroupSummary = {
  id: string;
  name: string;
  role: string;
  memberCount: number;
  unreadCount: number;
  announcement: string;
  ownerUserCode: string;
  invitedByUserCode: string;
  mls?: boolean;
};

export type OnlineProfile = { displayName: string; userCode: string; role: string; friendship: string };

export type BridgeError = {
  code: string;
  message: string;
  retryable: boolean;
  source: 'bridge' | 'controller' | 'server';
  commandId?: string;
  /** Set when the host refused a join code: tries left, or how long this source is locked. */
  joinFailure?: { attemptsLeft: number; lockSeconds: number };
};

export type RoomSummary = {
  roomName: string;
  memberCount: number;
  unreadCount: number;
  ownerCode?: string;
  private?: boolean;
  canManage?: boolean;
  passwordRequired?: boolean;
  mls?: boolean;
};

export type DirectMessageSummary = {
  displayName: string;
  userCode: string;
  unreadCount: number;
  mls?: boolean;
  selfDevice?: boolean;
  isBot?: boolean;
  botType?: string;
};

export type MessageAttachment = {
  attachmentId: string;
  fileName: string;
  logicalSize: number;
  transport?: 'tls';
  status?: 'available' | 'downloading' | 'verified-failed' | 'expired';
  receivedChunks?: number;
  totalChunks?: number;
};

export type BotConfirmCardData = {
  card_id: string;
  title: string;
  description: string;
  status: 'pending' | 'approved' | 'rejected' | string;
  allow_label?: string;
  deny_label?: string;
};

export type BotPermissions = {
  basic_chat: boolean;
  rich_media: boolean;
  room_actions: boolean;
};

export type AccountBot = {
  bot_id: string;
  owner_code: string;
  bot_type: 'dsh' | 'astrbot' | 'open' | string;
  display_name: string;
  avatar: string;
  visibility_scope: 'self_dm' | 'selected_groups' | string;
  allowed_group_ids: string[];
  trigger_mode: 'mention' | 'all' | string;
  permissions: BotPermissions;
  enabled: boolean;
  created_at: string;
  updated_at: string;
};

export type AccountBotWithToken = {
  bot: AccountBot;
  bot_token: string;
};

export type MessageItem = {
  messageId: string;
  displayName: string;
  userCode: string;
  time: string;
  createdAt?: string;
  content: string;
  selfMessage: boolean;
  systemMessage: boolean;
  deliveryState?: 'queued' | 'waiting' | 'sent' | 'delivered' | 'failed';
  attachment?: MessageAttachment;
  imageSize?: number;
  imagePeer?: string;
  imageGroup?: string;
  isBot?: boolean;
  botId?: string;
  botType?: string;
  reasoningContent?: string;
  streamState?: 'streaming' | 'done' | 'interrupted' | '';
  ephemeral?: boolean;
  confirmCard?: BotConfirmCardData;
  replyToMessageId?: string;
};

export type MemberSummary = {
  displayName: string;
  userCode: string;
  online: boolean;
  admin: boolean;
};

export type ConnectionApprovalRequest = {
  id: string;
  displayName: string;
  userCode: string;
  requestedAt: string;
  /** Seconds the host gave when the request arrived (60). */
  secondsLeft?: number;
};

export type HostDefaults = {
  available?: boolean;
  serverMissing?: boolean;
  portBusy?: boolean;
  reason?: string;
  unavailableReason?: string;
};

export type LanDiscoveredHost = {
  id: string;
  hostName: string;
  serverIp: string;
  serverPort: number;
  fingerprintSha256: string;
  /** Four digits derived from the host certificate, read aloud between owner and guest. */
  certificateCode?: string;
  known: boolean;
};

export type LanDiscoveryState = {
  scanning: boolean;
  hosts: LanDiscoveredHost[];
};

/** The owner's current join code; null or absent for everyone else. */
export type JoinCodeState = {
  code: string;
  secondsLeft: number;
  open: boolean;
  manualApproval: boolean;
};

export type JoinInvite = {
  uri: string;
  host: string;
  port: number;
  code: string;
  certificateCode: string;
};

export type PerformanceState = {
  mode: 'Automatic' | 'High' | 'Balanced' | 'Power Saving';
  effectiveMode: string;
  effectsEnabled: boolean;
  animationsEnabled: boolean;
  gradientsEnabled: boolean;
  animationDurationScale: number;
  observedFrameCount: number;
  observedFps: number;
  observedP95FrameMs: number;
  observedMaxFrameMs: number;
  automaticReason: string;
};

export type GraphicsState = {
  graphicsApi: string;
  renderer: string;
  vendor: string;
  hardwareAcceleration: boolean;
  softwareRendering: boolean;
  refreshRate: number;
  dpi: number;
  resolution: string;
};

export type DiagnosticsState = {
  enabled: boolean;
};

export type BridgeState = {
  schemaVersion: 1;
  edition?: 'lan' | 'online';
  dualMode?: boolean;
  sessionRole?: '' | 'online' | 'lan-host' | 'lan-member';
  onlineFiles?: boolean;
  onlineGroups?: boolean;
  botPersonaSync?: boolean;
  botPlatform?: boolean;
  groupManagement?: boolean;
  groupAttachments?: boolean;
  groupHasMore?: boolean;
  e2eeGroupText?: boolean;
  e2eeDmText?: boolean;
  recoveryBackup?: boolean;
  connection: {
    phase: ConnectionPhase;
    statusText: string;
    retryable: boolean;
    reconnectAttempt?: number;
    lastError?: BridgeError;
  };
  identity: {
    displayName: string;
    userCode: string;
    admin: boolean;
  };
  navigation: {
    page: 'mode' | 'connect' | 'host' | 'workspace' | 'settings';
    activeConversation?: ConversationRef;
  };
  rooms: RoomSummary[];
  roomsHasMore?: boolean;
  roomsLoading?: boolean;
  directMessages: DirectMessageSummary[];
  groups?: GroupSummary[];
  groupMembers?: OnlineProfile[];
  friends?: OnlineProfile[];
  activeMessages: MessageItem[];
  searchHasMore?: boolean;
  searchLoading?: boolean;
  lanRoomRoles?: boolean;
  members: MemberSummary[];
  permissions: { activeRoomCanManage: boolean };
  connectionApprovals?: ConnectionApprovalRequest[];
  joinCode?: JoinCodeState | null;
  savedConnection: {
    serverIp: string;
    serverPort: number;
    username: string;
    userCode: string;
    caFile: string;
  };
  savedConnections?: {
    online: {
      serverIp: string;
      serverPort: number;
      username: string;
      userCode: string;
      caFile: string;
    };
    lan: {
      serverIp: string;
      serverPort: number;
      username: string;
      userCode: string;
      caFile: string;
    };
  };
  lanDiscovery?: LanDiscoveryState;
  hostDefaults?: HostDefaults;
  performance?: PerformanceState;
  graphics?: GraphicsState;
  diagnostics?: DiagnosticsState;
};

export type BridgeCommand = {
  id: string;
  type: string;
  payload: Record<string, unknown>;
};

export type BotPersonaBody = {
  persona_id: string;
  bot_user_code: string;
  system_prompt: string;
  custom_error_message: string;
};

export type BotPersonaSummary = { persona_id: string; bot_user_code: string; revision: number };

export type CommandResult = {
  id: string;
  ok: boolean;
  error?: BridgeError;
  certificateFile?: string;
  joinInvite?: JoinInvite;
  imageUrl?: string;
  botSettings?: {
    revision: number;
    settings: { endpoint: string; source_id: string; provider_id: string; persona_id: string };
    openapiKey?: string;
  };
  botPersona?: {
    personas?: BotPersonaSummary[];
    persona?: BotPersonaBody;
    revision?: number;
  };
  botPlatform?: {
    bots?: AccountBot[];
    bot?: AccountBot;
    created?: AccountBotWithToken;
    deletedBotId?: string;
    messageId?: string;
    confirmCard?: BotConfirmCardData;
    streamState?: string;
  };
  recoveryCode?: string;
  recoveryBackup?: {
    revision?: number;
    byteSize?: number;
    updatedAt?: string;
    restoredMessages?: number;
    restoredGroups?: number;
    deleted?: boolean;
  };
};

export type AttachmentEventPayload =
  | { type: 'attachment.init'; attachmentId: string; uploadId: string;
      chunkSize: number; chunkIndex: number; receivedIndexes: number[];
      expiresAt: string; content: string;
      // Plaintext bytes from the native transfer; optional for older bridge events.
      logicalSize?: number; fileName?: string }
  | { type: 'attachment.chunk'; attachmentId: string; chunkIndex: number;
      content: string }
  | { type: 'attachment.resume'; attachmentId: string;
      receivedIndexes: number[] }
  | { type: 'attachment.commit'; attachmentId: string; content: string }
  | { type: 'manifest'; attachmentId: string; chunkSize: number;
      content: string }
  | { type: 'error'; code: string; message: string };

export type AttachmentEvent = {
  type: 'attachment.event';
  id: string;
  payload: AttachmentEventPayload;
};

export interface ChatBridgeClient {
  currentStateJson(): string;
  dispatch(command: BridgeCommand): void;
  subscribe(listener: (state: BridgeState) => void): () => void;
  subscribeCommandResult(listener: (result: CommandResult) => void): () => void;
  subscribeAttachmentEvents(listener: (event: AttachmentEvent) => void): () => void;
  subscribeBridgeError(listener: (error: BridgeError) => void): () => void;
  subscribePresence(listener: (message: string) => void): () => void;
}
