# Surveo

*[Version française](README.fr.md)*

Surveo helps teachers run a session in a computer lab (practical work,
tutorials, training): know which computers are present and where they
sit in the room, follow how the work is progressing, hand out and
collect files, communicate with students, and take control when needed.

> **Project status: in development.** Surveo is being completely
> rewritten from an early prototype. The trial version covers the
> session (room layout, screen thumbnails, opening, extending and
> closing the session, returning computers to their original state),
> classroom control (paused screens, web filtering, blocked
> applications, exam mode), teaching (lab templates, step tracking,
> submissions, file distribution, polls), communication (messages,
> chat, help requests, screen broadcasting, a student's screen viewed
> full size), updates of the student computers and of the other
> consoles through the console that hosts the relay, signed by the
> project, pairing further consoles with a code, rooms, layouts and
> common lists shared by every console of the school, several
> consoles joined to one session, spotting games on the student
> computers, where nothing but a hint leaves the computer, and
> detection of harassment and distress, disabled by default: what the
> student types is analysed on their computer, and only an alert leaves
> it, never the text (its model is still on trial).

## Principles

- **Designed for the classroom.** Surveo shows what the teacher would
  see while walking around the room during the session, and nothing
  more by default.
- **Self-contained.** No account required, no Internet connection
  required: a teacher on their own can use it in their room.
- **No administrator rights needed.** It can be installed on student
  computers even when the teacher is not an administrator; deployment
  by the IT department remains possible.
- **Transparent.** Students know when their computer is connected to a
  session, and computers return to their original state at the end.
- **Respectful of data.** Data minimisation, sensitive processing
  disabled by default and subject to the institution's decision,
  hosting in France for the hosted version.

## Target platforms

- First version: Windows and Linux.
- Considered later: macOS, ChromeOS.

## Building

From Linux (Fedora), with Rust, Node.js, the WebKitGTK and PipeWire
development libraries, and the MinGW toolchain for Windows:

```sh
scripts/build.sh            # Linux and Windows, in dist/
scripts/build.sh --linux-seul
```

Each archive contains the agent, the console (with its built-in relay)
and trial instructions, as well as, in `mises-a-jour/`, this version's
agent for each system, signed with the project key: the console offers
it to older computers. The project key is created once
(`surveo-signer cle ~/.config/surveo/cle-projet.json`), kept outside the
repository, and its public part is recorded in
`crates/surveo-identity/src/release.rs`. Tests: `cargo test` (after a
first build of the user interfaces,
`cd ui && npm ci && npm run build`).

## Documentation

- [SPEC.md](SPEC.md) (in French): what Surveo does, from the user's
  point of view.
- [IMPL.md](IMPL.md) (in French): how it is built, and in what order.
- [maquette/console-surveo.html](maquette/console-surveo.html): clickable
  mockup of the interface (teacher console and student computer), with
  fictitious data. Open it in a browser.

## License

Surveo is free software distributed under the European Union Public
Licence **EUPL 1.2** (see [LICENSE](LICENSE)). The licence text exists
in all official languages of the European Union, with the same legal
value:
<https://interoperable-europe.ec.europa.eu/collection/eupl/eupl-text-eupl-12>.

"Surveo" is the name of the project; using it to designate a derived
version is not covered by the code licence.
