import forge.*; import forge.ai.*; import forge.game.*; import forge.game.card.*; import forge.game.phase.*;
import forge.game.player.*; import forge.game.spellability.*; import forge.game.zone.*; import forge.game.mana.*;
import forge.game.keyword.Keyword; import forge.game.combat.*; import forge.item.*; import forge.model.FModel; import forge.gui.GuiBase; import forge.deck.Deck;
import java.io.*; import java.nio.file.*; import java.util.*;

/**
 * Plays one card on a fixed board in Forge and writes down what came of it. It's cast, or it's on the
 * table already and dies, is used, or goes round once: attacks, both turns pass, until my next combat.
 */
public class Duel {
    static final String[] KW = {"Flying","First Strike","Double Strike","Deathtouch","Haste","Hexproof","Indestructible","Lifelink","Menace","Reach","Trample","Vigilance","Defender","Shroud"};
    static List<String> board; // "0 battlefield Grizzly Bears"
    static Random rnd;
    static String mode;
    static Card it;

    static Card put(Game g, Player p, String name, ZoneType z) {
        PaperCard pc = FModel.getMagicDb().getCommonCards().getCard(name);
        if (pc == null) return null;
        Card c = Card.fromPaperCard(pc, p);
        c.setGameTimestamp(g.getNextTimestamp());
        p.getZone(z).add(c);
        if (z == ZoneType.Battlefield) c.setSickness(false);
        return c;
    }

    static String name(Card c) { String n = c.getName(); return n.endsWith(" Token") ? n.substring(0, n.length() - 6) : n; }
    static String names(Player p, ZoneType z) {
        List<String> l = new ArrayList<>();
        for (Card c : p.getCardsIn(z)) l.add(name(c));
        Collections.sort(l); return String.join(", ", l);
    }
    static String describe(Game g) {
        StringBuilder out = new StringBuilder();
        for (Player p : g.getRegisteredPlayers()) {
            out.append("life ").append(p.getLife()).append(" poison ").append(p.getPoisonCounters()).append(" library ").append(p.getCardsIn(ZoneType.Library).size())
               .append(" hand [").append(names(p, ZoneType.Hand)).append("] graveyard [").append(names(p, ZoneType.Graveyard)).append("] exile [").append(names(p, ZoneType.Exile)).append("] table [");
            List<String> l = new ArrayList<>();
            for (Card c : p.getCardsIn(ZoneType.Battlefield)) {
                StringBuilder s = new StringBuilder(c.isFaceDown() ? "face down" : name(c));
                if (c.isCreature()) s.append(" ").append(c.getNetPower()).append("/").append(c.getNetToughness());
                if (c.getDamage() > 0) s.append(" damage ").append(c.getDamage());
                if (c.isTapped() && !c.isLand()) s.append(" tapped");
                List<String> cs = new ArrayList<>();
                for (com.google.common.collect.Multiset.Entry<CounterType> e : c.getCounters().entrySet()) cs.add(e.getElement().getName().toLowerCase() + ":" + e.getCount());
                Collections.sort(cs); for (String x : cs) s.append(" ").append(x);
                for (String k : KW) if (c.hasKeyword(k)) s.append(" ").append(k.toLowerCase());
                if (c.getAttachedTo() != null) s.append(" on ").append(name(c.getAttachedTo()));
                l.add(s.toString());
            }
            Collections.sort(l); out.append(String.join("; ", l)).append("] || ");
        }
        return out.toString();
    }

    /** Picks modes and types at random, where Forge's own player would pick what looks best or nothing. */
    static class Anything extends PlayerControllerAi {
        Anything(Game g, Player p) { super(g, p, p.getLobbyPlayer()); }
        @Override public List<AbilitySub> chooseModeForAbility(SpellAbility sa, List<AbilitySub> all, int min, int max, boolean repeat) {
            List<AbilitySub> left = new ArrayList<>(all), out = new ArrayList<>();
            int n = min + (max > min ? rnd.nextInt(max - min + 1) : 0);
            while (out.size() < n && !left.isEmpty()) {
                AbilitySub m = left.remove(rnd.nextInt(left.size()));
                m.setActivatingPlayer(sa.getActivatingPlayer());
                if (aim(m)) out.add(m);
            }
            return out;
        }
        @Override public List<SpellAbility> chooseSpellAbilityToPlay() { return null; }
        @Override public void declareAttackers(Player who, Combat combat) {
            Player other = who.getOpponents().get(0);
            if (it != null && it.isInPlay() && it.isCreature() && it.getController() == who && CombatUtil.canAttack(it, other)) combat.addAttacker(it, other);
        }
        @Override public void declareBlockers(Player who, Combat combat) {}
        @Override public String chooseSomeType(String kind, SpellAbility sa, Collection<String> valid, boolean optional) {
            String[] here = {"Bear", "Angel", "Giant", "Drake", "Thopter", "Ogre"};
            List<String> l = new ArrayList<>(); for (String h : here) if (valid.contains(h)) l.add(h);
            return l.isEmpty() ? super.chooseSomeType(kind, sa, valid, optional) : l.get(rnd.nextInt(l.size()));
        }
    }

    static boolean aim(SpellAbility sa) {
        for (SpellAbility s = sa; s != null; s = s.getSubAbility()) {
            if (!s.usesTargeting()) continue;
            s.resetTargets();
            int min = s.getMinTargets(), max = Math.min(s.getMaxTargets(), 3);
            int n = min + (max > min ? rnd.nextInt(max - min + 1) : 0);
            for (int i = 0; i < n; i++) {
                List<GameObject> all = new ArrayList<>();
                for (Card e : CardUtil.getValidCardsToTarget(s)) if (!s.getTargets().contains(e) && s.canTarget(e)) all.add(e);
                for (Player e : s.getActivatingPlayer().getGame().getPlayers()) if (!s.getTargets().contains(e) && s.canTarget(e)) all.add(e);
                if (all.isEmpty()) { if (i < min) return false; break; }
                s.getTargets().add(all.get(rnd.nextInt(all.size())));
            }
        }
        return true;
    }

    static String play(String card, long seed) {
        rnd = new Random(seed); forge.util.MyRandom.setRandom(new Random(seed));
        List<RegisteredPlayer> ps = new ArrayList<>();
        for (int i = 0; i < 2; i++) ps.add(new RegisteredPlayer(new Deck()).setPlayer(new LobbyPlayerAi("p" + i, null)));
        GameRules rules = new GameRules(GameType.Constructed);
        Match m = new Match(rules, ps, "duel");
        Game g = new Game(ps, rules, m);
        g.setAge(GameStage.Play);
        for (Player p : g.getPlayers()) p.dangerouslySetController(new Anything(g, p));
        Player me = g.getPlayers().get(0);
        for (String b : board) {
            String[] f = b.split(" ", 3);
            if (put(g, g.getPlayers().get(Integer.parseInt(f[0])), f[2], ZoneType.smartValueOf(f[1])) == null) return "ERROR no " + f[2];
        }
        it = null;
        Card c;
        if (mode.equals("cast")) c = put(g, me, card, ZoneType.Hand);
        else {
            it = put(g, me, card, ZoneType.Battlefield);
            if (it == null) return "ERROR unknown card";
            if (!it.isPermanent()) return "ERROR doesn't stay";
            // Put there without having entered, these fall off or start wrong.
            if (it.isAura() || it.isSaga()) return "ERROR has to enter";
            c = mode.equals("die") ? put(g, me, "Murder", ZoneType.Hand) : it;
        }
        if (c == null) return "ERROR unknown card";
        g.getPhaseHandler().devModeSet(PhaseType.MAIN1, me);
        g.getAction().checkStateEffects(true);
        for (byte col : new byte[]{1, 2, 4, 8, 16, 32}) for (int i = 0; i < 4; i++) me.getManaPool().addMana(new Mana(col, c, null, me));
        if (mode.equals("round")) {
            me.getManaPool().resetPool();
            PhaseHandler ph = g.getPhaseHandler();
            int turn = ph.getTurn();
            for (int i = 0; i < 5000 && !g.isGameOver() && !(ph.getTurn() == turn + 2 && ph.is(PhaseType.COMBAT_BEGIN)); i++) ph.mainLoopStep();
            return describe(g);
        }
        List<SpellAbility> ways = new ArrayList<>();
        for (SpellAbility sa : c.getAllPossibleAbilities(me, true))
            if (mode.equals("use") ? !sa.isSpell() && !sa.isLandAbility() && !sa.isManaAbility() : sa.isSpell() || sa.isLandAbility()) ways.add(sa);
        if (ways.isEmpty()) return "ERROR can't be cast";
        SpellAbility sa = ways.get(rnd.nextInt(ways.size()));
        sa.setActivatingPlayer(me);
        if (sa.isLandAbility()) { sa.resolve(); g.getAction().checkStateEffects(true); }
        else {
            if (mode.equals("die")) { if (!it.isCreature() || !sa.canTarget(it)) return "ERROR no target"; sa.getTargets().add(it); }
            else if (!aim(sa)) return "ERROR no target";
            if (!ComputerUtil.handlePlayingSpellAbility(me, sa, null)) return "ERROR not paid";
        }
        for (int i = 0; i < 60; i++) {
            g.getStack().addAllTriggeredAbilitiesToStack();
            if (g.getStack().isEmpty()) break;
            g.getStack().resolveStack();
            g.getAction().checkStateEffects(true);
        }
        return describe(g);
    }

    public static void main(String[] a) throws Exception {
        System.setProperty("java.awt.headless", "true");
        PrintStream real = System.out; System.setOut(new PrintStream(OutputStream.nullOutputStream())); System.setErr(new PrintStream(OutputStream.nullOutputStream()));
        GuiBase.setInterface(new GuiDesktop());
        FModel.initialize(null, null);
        board = Files.readAllLines(Paths.get(a[0]));
        int seeds = Integer.parseInt(a[2]);
        mode = a[3];
        for (String card : Files.readAllLines(Paths.get(a[1]))) {
            for (int s = 0; s < seeds; s++) {
                String r;
                final long seed = s;
                java.util.concurrent.FutureTask<String> t = new java.util.concurrent.FutureTask<>(() -> play(card, seed));
                Thread th = new Thread(null, t, "Game", 1 << 26); th.setDaemon(true); th.start();
                try { r = t.get(20, java.util.concurrent.TimeUnit.SECONDS); }
                catch (java.util.concurrent.TimeoutException e) { r = "ERROR slow"; }
                catch (java.util.concurrent.ExecutionException e) { Throwable x = e.getCause(); r = "ERROR " + x + " " + (x.getStackTrace().length > 0 ? x.getStackTrace()[0] : ""); }
                real.println(card + "\t" + s + "\t" + r.replace('\n', ' ')); 
            }
            real.flush();
        }
        System.exit(0);
    }
}
