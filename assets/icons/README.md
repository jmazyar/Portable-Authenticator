# Service icons

Brand icons the app can show on account cards. They are built into the executable, so the
app stays a single portable file.

## Where they come from

The icons are from [Simple Icons](https://simpleicons.org) 16.41.0, released under CC0 (see
[LICENSE.md](LICENSE.md)). The set is limited to services listed on
[2fa.directory](https://2fa.directory) as supporting authenticator apps, plus other common
sign-in services. Icons that Simple Icons publishes under a license with conditions, such as
attribution or share-alike, are left out.

The logos are trademarks of their owners. They are shown only to help you recognize your
accounts, and do not imply any endorsement. Some brands, such as Microsoft, Amazon and
LinkedIn, asked Simple Icons to remove their logos, so they are not included. For those
accounts, choose a picture of your own in the app.

## Adding or changing an icon

Each file is one SVG named after the icon, for example `github.svg`:

- a 24×24 `viewBox`,
- a `<title>` with the service's name, which the app shows and matches against account
  issuers,
- a single `<path>` with the brand color in its `fill` attribute and the shape in `d`.

```svg
<svg role="img" viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg"><title>Example</title><path fill="#1A73E8" d="M12 2 L22 22 L2 22 Z"/></svg>
```

Rebuild the app after adding or changing files. The build stops with a message naming any
file that doesn't follow this format.
