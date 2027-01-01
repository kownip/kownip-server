import { FilterIcon, GlobeIcon, LinkIcon, SearchIcon, ServerIcon, SettingsIcon, ViewListIcon } from '@kow/shared'
import type { ClientKind } from '../api/queries/downloadClients'
import delugeIcon from '../assets/download-engines/deluge.png?no-inline'
import nzbgetIcon from '../assets/download-engines/nzbget.svg?no-inline'
import qbittorrentIcon from '../assets/download-engines/qbittorrent.svg?no-inline'
import sabnzbdIcon from '../assets/download-engines/sabnzbd.svg?no-inline'
import transmissionIcon from '../assets/download-engines/transmission.svg?no-inline'

interface EngineFeature {
  title: string
  text: string
  icon: typeof GlobeIcon
}

interface EngineDetails {
  logo: string
  about: string
  features: EngineFeature[]
  needs: string[]
}

export const ENGINE_DETAILS: Partial<Record<ClientKind, EngineDetails>> = {
  qbittorrent: {
    logo: qbittorrentIcon,
    about: 'An open-source alternative to µTorrent. qBittorrent offers the same features across Windows, macOS, Linux, FreeBSD and OS/2.',
    features: [
      { title: 'Search and RSS', text: 'Search several torrent sites at once. Filter by category or automate downloads from RSS feeds with regular expressions.', icon: SearchIcon },
      { title: 'Torrent Support', text: 'Open magnet links, join private torrents and use encrypted connections. Supports distributed peer discovery and peer exchange.', icon: LinkIcon },
      { title: 'Download Controls', text: 'Queue torrents, set file priorities or download files in order. Schedule bandwidth limits or create new torrents.', icon: ViewListIcon },
      { title: 'Remote Access', text: 'Manage downloads in the browser with the Web UI. The desktop and web interfaces have a similar layout.', icon: ServerIcon },
      { title: 'Network Settings', text: 'Filter peers by IP address. Supports IPv6 and automatic port forwarding through UPnP or NAT-PMP.', icon: FilterIcon },
      { title: 'Ad-free and Multilingual', text: 'The volunteer-built client has no ads and is available in about 70 languages.', icon: GlobeIcon },
    ],
    needs: ['Enable the Web UI in qBittorrent.', 'Enter its Web UI host, port, user name and password.'],
  },
  transmission: {
    logo: transmissionIcon,
    about: 'A free, open-source BitTorrent client with a simple interface for macOS, Windows and Linux.',
    features: [
      { title: 'Low Resource Use', text: 'Transmission uses little memory, which suits home servers and NAS devices.', icon: ServerIcon },
      { title: 'Desktop and Web Access', text: 'Use the native desktop interface or manage transfers through a browser.', icon: GlobeIcon },
      { title: 'Transfer Controls', text: 'Watch folders for new torrents, edit trackers, block unwanted peers and set speed limits.', icon: SettingsIcon },
      { title: 'Privacy', text: 'The project ships without ads, tracking or bundled toolbars.', icon: FilterIcon },
    ],
    needs: ['Enable remote access (RPC) in Transmission.', 'Enter the RPC host and port. If RPC authentication is enabled, also enter its user name and password.'],
  },
  deluge: {
    logo: delugeIcon,
    about: 'A BitTorrent client built around a background service that can run on a different computer from its interface.',
    features: [
      { title: 'Background Service', text: 'The Deluge daemon manages transfers using libtorrent, including when the interface is closed.', icon: ServerIcon },
      { title: 'Three Interfaces', text: 'Manage the same daemon through the desktop app, a web browser or the command line.', icon: GlobeIcon },
      { title: 'Plugins', text: 'Add features through plugins. The Label plugin lets kownip group its torrents.', icon: SettingsIcon },
    ],
    needs: ['Run Deluge Web UI and add a Deluge daemon to its connection list.', 'Enable the Label plugin.', 'Enter the Web UI host, port and password.'],
  },
  sabnzbd: {
    logo: sabnzbdIcon,
    about: 'A free, open-source Usenet newsreader that automates downloads from NZB files.',
    features: [
      { title: 'Platforms', text: 'Run SABnzbd on Windows, macOS, Unix or a NAS. Access the server from any device with a web browser.', icon: ServerIcon },
      { title: 'Desktop, Tablet and Phone', text: 'The Glitter interface adapts to your screen. Apps such as nzb360 for Android and Sable for iOS can also control downloads.', icon: GlobeIcon },
      { title: 'Integrations and Automation', text: 'Connect tools such as Sonarr, SickChill, Radarr, Headphones and Lidarr. SABnzbd can also read RSS feeds, run scripts and send notifications.', icon: LinkIcon },
      { title: '16 languages', text: 'The interface supports English, Danish, German, Spanish, French, Dutch, Norwegian Bokmål, Polish, Brazilian Portuguese, Romanian, Finnish, Swedish, Russian, Serbian, Hebrew, and Simplified Chinese.', icon: ViewListIcon },
    ],
    needs: ['Enter the SABnzbd Host and port.', 'Copy the API key from Config → General.'],
  },
  nzbget: {
    logo: nzbgetIcon,
    about: 'A lightweight NZB downloader for Usenet. It runs on Windows, macOS, Linux and NAS devices.',
    features: [
      { title: 'Download Performance', text: 'Download across several connections while keeping memory and CPU use low.', icon: ServerIcon },
      { title: 'Queue and Schedule', text: 'Manage priorities and download schedules from the web interface.', icon: ViewListIcon },
      { title: 'Repair and Unpacking', text: 'Check downloads, repair damaged files and unpack archives automatically.', icon: SettingsIcon },
      { title: 'Automation', text: 'Connect other applications through the API or customize post-processing with scripts.', icon: LinkIcon },
    ],
    needs: ['Enter the NZBGet control host and port.', 'Use the user name and password from ControlUsername and ControlPassword.'],
  },
}
