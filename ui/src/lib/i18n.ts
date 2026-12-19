import type { Locale } from './ipc';

export const locales: readonly Locale[] = ['vi', 'en'];
const storageKey = 'parley.locale';

export function detectLocale(languages: readonly string[] = navigator.languages): Locale {
  return languages[0]?.toLowerCase().startsWith('vi') ? 'vi' : 'en';
}

export function initialLocale(storage: Pick<Storage, 'getItem'> = localStorage): Locale {
  const saved = storage.getItem(storageKey);
  return saved === 'vi' || saved === 'en' ? saved : detectLocale();
}

export function saveLocale(locale: Locale, storage: Pick<Storage, 'setItem'> = localStorage) {
  storage.setItem(storageKey, locale);
}

export const localeNames: Record<Locale, string> = { vi: 'Tiếng Việt', en: 'English' };

const en = {
  language: 'Language',
  title: 'Providers',
  intro: 'Speech-to-text, translation and assistant services use your own API keys. Keys are kept in the operating system keychain and never shown again.',
  loading: 'Loading providers…',
  loadFailed: 'Could not load provider settings.',
  retry: 'Try again',
  noAdapters: 'This build has no provider adapters yet. Provider settings will appear here once adapters are installed.',
  noProfiles: 'No profiles yet. Add one to start using a provider.',
  addProfile: 'Add profile',
  edit: 'Edit',
  test: 'Test connection',
  testing: 'Testing…',
  testOk: 'Connected in {ms} ms',
  kind_stt: 'Speech-to-text',
  kind_translate: 'Translation',
  kind_llm: 'Assistant',
  locality_cloud: 'Cloud',
  locality_local: 'Local',
  keySaved: 'Key saved',
  keyMissing: 'Key missing',
  noKeyNeeded: 'No key needed',
  newProfile: 'New profile',
  editProfile: 'Edit profile',
  adapter: 'Provider',
  chooseAdapter: 'Choose a provider',
  name: 'Profile name',
  settings: 'Settings',
  keys: 'Keys',
  keyKeepHint: 'Saved. Leave blank to keep the current key.',
  keyReplaceAll: 'Entering a key replaces all keys of this profile; fill in every required key.',
  required: 'required',
  insecure: 'Allow unencrypted HTTP to other devices on my network',
  insecureWarning: 'Traffic to non-local HTTP addresses is not encrypted. Anyone on the network can read the audio and text sent. Keys are never sent over such connections.',
  insecureAccept: 'I understand, allow it',
  cancel: 'Cancel',
  save: 'Save',
  saving: 'Saving…',
  saved: 'Profile saved.',
  sessionOnlyTitle: 'The key was not saved to the keychain',
  sessionOnlyBody: 'The profile settings were saved, but the key is not stored. You can use the key for this session only; it is kept in memory and forgotten when Parley closes.',
  sessionOnlyUse: 'Use for this session only',
  sessionOnlyDiscard: 'Discard key',
  sessionOnlySaved: 'Key is active for this session only.',
  linuxKeychainHelp: 'On Linux, install and unlock a Secret Service keychain (GNOME Keyring or KWallet), then enter the key again.',
  fieldError_required: 'This field is required.',
  fieldError_number: 'Enter a number.',
  fieldError_integer: 'Enter a whole number.',
  fieldError_json: 'Enter valid JSON.',
  formInvalid: 'Check the highlighted fields.',
} as const;

export type MessageKey = keyof typeof en;

const vi: Record<MessageKey, string> = {
  language: 'Ngôn ngữ',
  title: 'Nhà cung cấp',
  intro: 'Dịch vụ nhận dạng giọng nói, dịch và trợ lý dùng API key của bạn. Key được giữ trong keychain của hệ điều hành và không bao giờ hiển thị lại.',
  loading: 'Đang tải nhà cung cấp…',
  loadFailed: 'Không tải được cài đặt nhà cung cấp.',
  retry: 'Thử lại',
  noAdapters: 'Bản build này chưa có adapter nhà cung cấp nào. Cài đặt sẽ xuất hiện ở đây khi có adapter.',
  noProfiles: 'Chưa có profile nào. Thêm một profile để bắt đầu dùng nhà cung cấp.',
  addProfile: 'Thêm profile',
  edit: 'Sửa',
  test: 'Kiểm tra kết nối',
  testing: 'Đang kiểm tra…',
  testOk: 'Kết nối được, {ms} ms',
  kind_stt: 'Nhận dạng giọng nói',
  kind_translate: 'Dịch',
  kind_llm: 'Trợ lý',
  locality_cloud: 'Đám mây',
  locality_local: 'Trên máy',
  keySaved: 'Đã lưu key',
  keyMissing: 'Thiếu key',
  noKeyNeeded: 'Không cần key',
  newProfile: 'Profile mới',
  editProfile: 'Sửa profile',
  adapter: 'Nhà cung cấp',
  chooseAdapter: 'Chọn nhà cung cấp',
  name: 'Tên profile',
  settings: 'Cấu hình',
  keys: 'Key',
  keyKeepHint: 'Đã lưu. Để trống để giữ key hiện tại.',
  keyReplaceAll: 'Nhập key sẽ thay toàn bộ key của profile này; hãy điền đủ các key bắt buộc.',
  required: 'bắt buộc',
  insecure: 'Cho phép HTTP không mã hóa tới thiết bị khác trong mạng',
  insecureWarning: 'Kết nối HTTP tới địa chỉ ngoài máy này không được mã hóa. Người khác trong mạng có thể đọc audio và văn bản gửi đi. Key không bao giờ được gửi qua kết nối này.',
  insecureAccept: 'Tôi hiểu, cho phép',
  cancel: 'Hủy',
  save: 'Lưu',
  saving: 'Đang lưu…',
  saved: 'Đã lưu profile.',
  sessionOnlyTitle: 'Chưa lưu được key vào keychain',
  sessionOnlyBody: 'Cấu hình profile đã được lưu nhưng key thì chưa. Bạn có thể dùng key chỉ cho phiên này; key nằm trong bộ nhớ và bị xóa khi đóng Parley.',
  sessionOnlyUse: 'Chỉ dùng cho phiên này',
  sessionOnlyDiscard: 'Bỏ key',
  sessionOnlySaved: 'Key chỉ có hiệu lực trong phiên này.',
  linuxKeychainHelp: 'Trên Linux, hãy cài và mở khóa keychain Secret Service (GNOME Keyring hoặc KWallet), rồi nhập lại key.',
  fieldError_required: 'Trường này bắt buộc.',
  fieldError_number: 'Hãy nhập một số.',
  fieldError_integer: 'Hãy nhập số nguyên.',
  fieldError_json: 'Hãy nhập JSON hợp lệ.',
  formInvalid: 'Kiểm tra lại các trường được đánh dấu.',
};

const enErrors = {
  KEYCHAIN_UNAVAILABLE: 'No system keychain is available.',
  KEYCHAIN_LOCKED: 'The system keychain is locked or access was denied.',
  PROVIDER_SECRET_MISSING: 'The key is missing. Enter it again.',
  PROVIDER_SECRET_INVALID: 'The stored key is unreadable. Enter it again.',
  PROVIDER_SECRET_PENDING: 'A previous key update did not finish. Enter the key again.',
  PROVIDER_CONFIG_INVALID: 'The settings are not valid for this provider.',
  PROVIDER_PROFILE_NOT_FOUND: 'This profile no longer exists.',
  PROVIDER_AUTH: 'The provider rejected the key.',
  PROVIDER_RATE_LIMITED: 'The provider is rate limiting requests. Try again later.',
  PROVIDER_TIMEOUT: 'The provider did not respond in time.',
  PROVIDER_NETWORK: 'Could not reach the provider.',
  PROVIDER_QUOTA: 'The provider quota is exhausted.',
  PROVIDER_UNSUPPORTED_LANGUAGE: 'The provider does not support this language.',
  PROVIDER_ERROR: 'The provider returned an error.',
  CONFIG_STORE_FAILED: 'Could not write the settings file.',
  CONFIG_VERSION_UNSUPPORTED: 'The settings file was created by a newer Parley version.',
  SETTINGS_UNAVAILABLE: 'Settings are temporarily unavailable.',
  IPC_FAILED: 'Parley could not complete the request.',
} as const;

export type ErrorCode = keyof typeof enErrors;

const viErrors: Record<ErrorCode, string> = {
  KEYCHAIN_UNAVAILABLE: 'Máy không có keychain hệ thống.',
  KEYCHAIN_LOCKED: 'Keychain hệ thống đang khóa hoặc bị từ chối truy cập.',
  PROVIDER_SECRET_MISSING: 'Thiếu key. Hãy nhập lại.',
  PROVIDER_SECRET_INVALID: 'Không đọc được key đã lưu. Hãy nhập lại.',
  PROVIDER_SECRET_PENDING: 'Lần cập nhật key trước chưa hoàn tất. Hãy nhập lại key.',
  PROVIDER_CONFIG_INVALID: 'Cấu hình không hợp lệ với nhà cung cấp này.',
  PROVIDER_PROFILE_NOT_FOUND: 'Profile này không còn tồn tại.',
  PROVIDER_AUTH: 'Nhà cung cấp từ chối key.',
  PROVIDER_RATE_LIMITED: 'Nhà cung cấp đang giới hạn tần suất. Thử lại sau.',
  PROVIDER_TIMEOUT: 'Nhà cung cấp không phản hồi kịp.',
  PROVIDER_NETWORK: 'Không kết nối được tới nhà cung cấp.',
  PROVIDER_QUOTA: 'Đã hết hạn mức của nhà cung cấp.',
  PROVIDER_UNSUPPORTED_LANGUAGE: 'Nhà cung cấp không hỗ trợ ngôn ngữ này.',
  PROVIDER_ERROR: 'Nhà cung cấp trả về lỗi.',
  CONFIG_STORE_FAILED: 'Không ghi được file cài đặt.',
  CONFIG_VERSION_UNSUPPORTED: 'File cài đặt được tạo bởi phiên bản Parley mới hơn.',
  SETTINGS_UNAVAILABLE: 'Cài đặt tạm thời không dùng được.',
  IPC_FAILED: 'Parley không thực hiện được yêu cầu.',
};

export const catalogs = {
  en: { messages: en as Record<MessageKey, string>, errors: enErrors as Record<ErrorCode, string> },
  vi: { messages: vi, errors: viErrors },
} satisfies Record<Locale, unknown>;

export type Translate = ((key: MessageKey, params?: Record<string, string | number>) => string) & {
  error: (code: string) => string;
  locale: Locale;
};

export function translator(locale: Locale): Translate {
  const { messages: table, errors } = catalogs[locale];
  const t = ((key: MessageKey, params?: Record<string, string | number>) =>
    table[key].replace(/\{(\w+)\}/g, (_, name: string) => String(params?.[name] ?? ''))) as Translate;
  t.error = (code) => (errors as Record<string, string>)[code] ?? `${errors.IPC_FAILED} (${code})`;
  t.locale = locale;
  return t;
}
