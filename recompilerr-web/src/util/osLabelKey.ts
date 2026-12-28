/** The key of the name of a platform. */
export function osLabelKey(os: string) {
  switch (os) {
    case 'linux':
      return 'common_os_linux' as const;
    case 'steamdeck':
      return 'common_os_steamdeck' as const;
    case 'macos':
      return 'common_os_macos' as const;
    default:
      return 'common_os_windows' as const;
  }
}
