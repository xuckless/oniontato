# Org settings (draft, 2026-12-30)

What an org owner can set in the dashboard. Defaults are suggestions. **v1** marks the first release's set.

**Enforced by** matters: `S` the server can guarantee it. `C` clients are asked to honour it; a modified client can
ignore it. `E` the server can enforce it only in server-readable channels, because it can't see E2EE content.

## Identity and joining
| Setting | Default | By | v1 |
|---|---|---|---|
| Org name, icon, banner, description | | S | ✓ |
| Accent colour | violet | C | |
| Welcome message, rules to accept | none | S | |
| Join mode: invite only / approval / open | invite only | S | ✓ |
| Who may invite: owner / admins / everyone | admins | S | ✓ |
| Invite lifetime | 7 days | S | ✓ |
| Uses per invite | 1 | S | ✓ |
| Open invites per member | 10 | S | |
| Role given on joining | member | S | ✓ |
| Maximum members | none | S | ✓ |
| Allowed email domains (needs email) | off | S | |
| Guests allowed; guest lifetime | off; 7 days | S | |
| Reserved usernames | list | S | |
| Members may change display name / avatar | yes / yes | S | |
| Member directory visible to: all / shared channels / admins | all | S | ✓ |

## Roles and channels
| Setting | Default | By | v1 |
|---|---|---|---|
| Custom roles and their permissions | off | S | |
| Who may create channels | admins | S | ✓ |
| Who may create group chats | everyone | S | ✓ |
| Group chat size | 50 | S | ✓ |
| Channels / groups per org | 200 / none | S | |
| Announcement channels (only some may post) | allowed | S | |
| Private channels | allowed | S | ✓ |
| Default channels for new members | general | S | ✓ |
| Who may mention everyone | admins | C | |
| Direct messages: everyone / shared channels / off | everyone | S | ✓ |

## Messages
| Setting | Default | By | v1 |
|---|---|---|---|
| Maximum message size | 16 KB | S | ✓ |
| Messages per minute, per member | 60 | S | ✓ |
| Slow mode, per channel | off | S | |
| Editing allowed; time window | yes; none | C | ✓ |
| Deleting own messages; time window | yes; none | C | ✓ |
| Moderators may remove others' messages | yes | S | ✓ |
| Disappearing messages: off / optional / forced | optional | C | ✓ |
| Disappearing timer: default, shortest, longest | 7 d, 1 min, 90 d | C | ✓ |
| Reactions, replies, threads | on, on, off | C | |
| Pins per channel | 50 | S | |
| Link previews (made by the sender) | off | C | |
| Read receipts: off / optional / on | optional | C | ✓ |
| Typing indicators, presence | on, on | S | |
| Blocked words | none | E | |
| Forwarding, copying text | allowed | C | |

## Files
| Setting | Default | By | v1 |
|---|---|---|---|
| File sharing | on | S | ✓ |
| Largest file | 100 MB | S | ✓ |
| Upload per member per day | 1 GB | S | ✓ |
| Download per member per day | 5 GB | S | ✓ |
| Upload / download speed per member | none | S | |
| Storage per member / for the org | 5 GB / 50 GB | S | ✓ |
| When full: refuse / delete oldest | refuse | S | ✓ |
| Files expire after | 30 days | S | ✓ |
| Allowed / blocked file types | all | E | |
| Remove photo location data before sending | on | C | ✓ |
| Image and video quality cap | original | C | |
| Automatic download limit | 10 MB | C | |

## Calls
| Setting | Default | By | v1 |
|---|---|---|---|
| Voice, video, screen sharing | on, on, on | S | ✓ |
| Who may start group calls | everyone | S | ✓ |
| People per call | 8 | S | ✓ |
| Calls at once | 4 | S | ✓ |
| Longest call | none | S | |
| Video resolution / frame rate cap | 1080p / 30 | C | ✓ |
| Bandwidth per call through the server | 20 Mbit/s | S | ✓ |
| Route: peer to peer allowed / always through the server (hides IPs) | peer allowed | C | ✓ |
| Screen audio | on | C | |
| In-call capture; tell the person captured | on; **on** | C | |

## Encryption and security
| Setting | Default | By | v1 |
|---|---|---|---|
| Server-readable channels allowed (see architecture-v2) | off | S | ✓ |
| Who may create them | owner | S | ✓ |
| Post-quantum suite required | on | S | |
| Warn or block when a contact's key changes | warn | C | ✓ |
| Devices per member | 5 | S | ✓ |
| New device needs admin approval | no | S | |
| Session length; sign out when idle | 24 h; none | S | ✓ |
| App lock required (biometric or PIN) | off | C | |
| Web client allowed | on | S | ✓ |
| Oldest client version allowed | none | S | ✓ |
| Allowed / blocked IP ranges | none | S | |
| Failed sign-in limit | 10 per hour | S | ✓ |
| Notification text: full / sender only / hidden | sender only | C | |

| Least strict privacy level: Standard / Private | Standard | C | ✓ |
| Pad message sizes | on | C | ✓ |

## Retention and privacy
| Setting | Default | By | v1 |
|---|---|---|---|
| Keep undelivered E2EE messages | 7 days | S | ✓ |
| Keep server-readable history | 1 year | S | ✓ |
| Keep unanswered join requests | 30 days | S | |
| Last seen stored | on | S | |
| Audit log; how long kept | on; 90 days | S | ✓ |
| Access log with IPs; how long kept | off; 7 days | S | ✓ |
| When a member leaves: keep / erase their data | erase | S | |
| Members may export / delete their account | yes / yes | S | |

## Moderation
| Setting | Default | By | v1 |
|---|---|---|---|
| Block, mute, time out, kick, ban | on | S | ✓ |
| Reports go to: owner / moderators | moderators | S | |
| Report includes the reported message (reporter agrees) | yes | C | |
| New-member limits: posting, files, links, for how long | off | S | |

## Server (server owner only)
| Setting | Default | By | v1 |
|---|---|---|---|
| Public address; certificate: automatic / own | | S | ✓ |
| Oniontato relay address | off | S | ✓ |
| HTTP and call ports | 443, 3478 | S | ✓ |
| Who may create orgs; how many | owner; 1 | S | ✓ |
| Data folder; disk space to keep free | app data; 5 GB | S | ✓ |
| Total bandwidth cap | none | S | ✓ |
| Backups: folder, how often, how many, encrypted | daily, 7, yes | S | ✓ |
| Start at login; keep the computer awake | on; off | S | ✓ |
| Updates: automatic / ask | ask | S | ✓ |
| Dashboard reachable from: this computer / network | this computer | S | ✓ |
| Log level, metrics | info, off | S | |
| Crash reports to the project | off | S | |

## Connections to other orgs (after 1.0)
| Setting | Default | By | v1 |
|---|---|---|---|
| Private links allowed; which orgs | off; none | S | |
| Public mesh groups joined | none | S | |
| Per link: messages, calls, files | messages only | S | |
| Members visible to linked orgs | only those who opt in | S | |
| First contact from outside: request / allowed / blocked | request | S | |
| Blocked orgs | none | S | |
