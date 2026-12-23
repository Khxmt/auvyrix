# How to get a Jamendo client ID

Auvyrix does not ship a Jamendo API key. Jamendo's API requires one for every request, and its terms
make credentials strictly personal and forbid disclosing them, so each listener registers their own
free developer account and enters their own **Client ID**. That ID also gives the listener their own
request allowance.

## What you need

- A free Jamendo developer account. One account per person; the credentials are strictly personal.
- The **Client ID** only. The portal's **Client secret** is not used by Auvyrix: reading a track and
  its download address need only the `client_id`. Do not paste the secret into Auvyrix, a bug report,
  a screenshot or the repository.

## Step by step

1. Open [devportal.jamendo.com](https://devportal.jamendo.com/signup) and sign up, or sign in if you
   already have a developer account.
2. Create an application for Auvyrix. The default **read only** plan is enough; do not request
   Read & Write, and no OAuth sign-in is involved. Jamendo's terms ask the description to link to the
   published application — use Auvyrix's project or release page.
3. Open the application and copy its **Client ID**. It is the short letters-and-digits identifier; the
   client secret beside it is not needed.
4. In Auvyrix open **Settings → Streaming → Jamendo** (its *Get an ID* button opens the portal), paste the Client ID and save. Auvyrix checks
   its shape (letters and digits, at most 64) and tests it with one small request before storing it.
5. The line below the field says whether it works. An ID that is refused is not stored, and the one
   before stays in use. *Remove* takes Jamendo out of Discover, with no restart needed. Playlists that already hold
   Jamendo tracks keep their rows and say why they do not play.

## Where it is stored

The Client ID goes to Windows Credential Manager under `Auvyrix/jamendo`. It is never written to
`settings.json`, which is plain text and is attached to bug reports. No command returns the ID to the
window once it is set. Only the Client ID is entered or stored; the client secret has no field and is
never asked for.

## What Jamendo receives

Searches and plays are sent to Jamendo with your Client ID. Jamendo's free plan is for non-commercial
use and currently states an allowance of 35,000 requests a month for a non-commercial application;
with your own ID, that allowance is yours. Keep the ID out of screenshots, bug reports and logs.

## If it does not work

| What you see | What it means |
|---|---|
| Jamendo does not accept this client ID (API code 5) | The ID is wrong, disabled or was not copied completely. Copy the Client ID again and re-enter it |
| Jamendo has suspended this client ID (API code 11) | Jamendo suspended that application. Nothing more is sent until it is changed; use another application's Client ID or contact Jamendo |
| A wait is shown (API code 6) | The request allowance was reached. Auvyrix sends nothing for one minute, doubling up to an hour, and shows the wait |
| Jamendo is absent from Discover | No Client ID is set. Check Settings → Streaming → Jamendo |

## Saving is not part of this

Jamendo albums play and have no Save control. The API exposes a download address when
`audiodownload_allowed` is true, but Jamendo's API terms also rule out applications offering offline
access. Auvyrix plays and does not save unless Jamendo confirms otherwise in writing; a client secret
does not change that. See [jamendo.md](jamendo.md#playing-not-saving).

## Why Auvyrix cannot provide one for you

An ID shipped inside the application could be read by anyone, which would disclose it and put every
listener on one shared allowance. That is why the field is per listener. See
[streaming.md](streaming.md#what-counts-as-a-source) and [jamendo.md](jamendo.md#whose-id).
