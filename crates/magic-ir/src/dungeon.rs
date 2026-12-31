//! The dungeons there are (CR 309). They're not in anybody's deck, so the engine brings them along.

pub struct Room {
    pub name: &'static str,
    /// What happens when you enter it.
    pub does: &'static str,
    /// Where its arrows go, by their places in the dungeon. None from the bottommost.
    pub leads_to: &'static [u8],
}

pub struct Dungeon {
    pub name: &'static str,
    /// The topmost comes first.
    pub rooms: &'static [Room],
}

impl Dungeon {
    /// As on the card, a line for each room.
    pub fn text(&self) -> String {
        let line = |room: &Room| {
            let to = room
                .leads_to
                .iter()
                .map(|&n| self.rooms[usize::from(n)].name);
            let to: Vec<&str> = to.collect();
            match to.is_empty() {
                true => room.printed(),
                false => format!("{} (Leads to: {})", room.printed(), to.join(", ")),
            }
        };
        let all: Vec<String> = self.rooms.iter().map(line).collect();
        all.join("\n")
    }
}

impl Room {
    pub fn printed(&self) -> String {
        format!("{} — {}", self.name, self.does)
    }
}

const fn room(name: &'static str, does: &'static str, leads_to: &'static [u8]) -> Room {
    Room {
        name,
        does,
        leads_to,
    }
}

/// Only by venturing into Undercity, and then no other (CR 701.49d).
pub const UNDERCITY: usize = 3;

pub const DUNGEONS: [Dungeon; 4] = [
    Dungeon {
        name: "Lost Mine of Phandelver",
        rooms: &[
            room("Cave Entrance", "Scry 1.", &[1, 2]),
            room(
                "Goblin Lair",
                "Create a 1/1 red Goblin creature token.",
                &[3, 4],
            ),
            room("Mine Tunnels", "Create a Treasure token.", &[4, 5]),
            room("Storeroom", "Put a +1/+1 counter on target creature.", &[6]),
            room(
                "Dark Pool",
                "Each opponent loses 1 life and you gain 1 life.",
                &[6],
            ),
            room(
                "Fungi Cavern",
                "Target creature gets -4/-0 until your next turn.",
                &[6],
            ),
            room("Temple of Dumathoin", "Draw a card.", &[]),
        ],
    },
    Dungeon {
        name: "Dungeon of the Mad Mage",
        rooms: &[
            room("Yawning Portal", "You gain 1 life.", &[1]),
            room("Dungeon Level", "Scry 1.", &[2, 3]),
            room("Goblin Bazaar", "Create a Treasure token.", &[4]),
            room(
                "Twisted Caverns",
                "Target creature can't attack until your next turn.",
                &[4],
            ),
            room("Lost Level", "Scry 2.", &[5, 6]),
            room(
                "Runestone Caverns",
                "Exile the top two cards of your library. You may play them.",
                &[7],
            ),
            room(
                "Muiral's Graveyard",
                "Create two 1/1 black Skeleton creature tokens.",
                &[7],
            ),
            room("Deep Mines", "Scry 3.", &[8]),
            room(
                "Mad Wizard's Lair",
                "Draw three cards and reveal them. You may cast one of them without paying its mana cost.",
                &[],
            ),
        ],
    },
    Dungeon {
        name: "Tomb of Annihilation",
        rooms: &[
            room("Trapped Entry", "Each player loses 1 life.", &[1, 2]),
            room(
                "Veils of Fear",
                "Each player loses 2 life unless they discard a card.",
                &[3],
            ),
            room(
                "Oubliette",
                "Discard a card and sacrifice a creature, an artifact, and a land.",
                &[4],
            ),
            room(
                "Sandfall Cell",
                "Each player loses 2 life unless they sacrifice a creature, artifact, or land of their choice.",
                &[4],
            ),
            room(
                "Cradle of the Death God",
                "Create The Atropal, a legendary 4/4 black God Horror creature token with deathtouch.",
                &[],
            ),
        ],
    },
    Dungeon {
        name: "Undercity",
        rooms: &[
            room(
                "Secret Entrance",
                "Search your library for a basic land card, reveal it, put it into your hand, then shuffle.",
                &[1, 2],
            ),
            room(
                "Forge",
                "Put two +1/+1 counters on target creature.",
                &[3, 4],
            ),
            room("Lost Well", "Scry 2.", &[4, 5]),
            room("Trap!", "Target player loses 5 life.", &[6]),
            room("Arena", "Goad target creature.", &[6, 7]),
            room("Stash", "Create a Treasure token.", &[7]),
            room("Archives", "Draw a card.", &[8]),
            room(
                "Catacombs",
                "Create a 4/1 black Skeleton creature token with menace.",
                &[8],
            ),
            room(
                "Throne of the Dead Three",
                "Reveal the top ten cards of your library. Put a creature card from among them onto the battlefield with three +1/+1 counters on it. It gains hexproof until your next turn. Then shuffle.",
                &[],
            ),
        ],
    },
];
