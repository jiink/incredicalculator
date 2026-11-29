package incredicalculator.minecraft;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.logging.Level;
import org.bukkit.World;
import org.bukkit.block.BlockFace;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.entity.Entity;
import org.bukkit.entity.Player;
import org.bukkit.plugin.java.JavaPlugin;

/**
 * Runs Incredicalculators in the world. {@code /calc spawn} builds one in
 * front of you; each is saved to {@code calculators.yml} and started again
 * when the server starts.
 */
public final class IncredicalculatorPlugin extends JavaPlugin {
    /** Scoreboard tag on every entity the plugin spawns. */
    static final String ENTITY_TAG = "incredicalculator";
    private static final String WASM_RESOURCE = "incredicalculator_minecraft.wasm";
    /** How far away {@code remove} and {@code reset} look for a calculator. */
    private static final double COMMAND_RANGE = 32;

    private final BlockPalette palette = new BlockPalette();
    private final List<Calculator> calculators = new ArrayList<>();
    private WasmCore.Compiled compiled;

    @Override
    public void onEnable() {
        try (InputStream wasm = getResource(WASM_RESOURCE)) {
            if (wasm == null) {
                throw new IOException(WASM_RESOURCE + " is missing from the plugin jar");
            }
            long start = System.nanoTime();
            compiled = WasmCore.Compiled.of(wasm.readAllBytes());
            getLogger().info("Compiled the calculator core in " + (System.nanoTime() - start) / 1_000_000 + " ms");
        } catch (IOException | RuntimeException e) {
            getLogger().log(Level.SEVERE, "Couldn't load the calculator core", e);
            getServer().getPluginManager().disablePlugin(this);
            return;
        }

        // Spawned entities aren't saved, but clear any left by a crash.
        for (World world : getServer().getWorlds()) {
            for (Entity entity : world.getEntities()) {
                if (entity.getScoreboardTags().contains(ENTITY_TAG)) {
                    entity.remove();
                }
            }
        }

        for (Placement placement : loadPlacements()) {
            startCalculator(placement);
        }
        getServer().getScheduler().runTaskTimer(this, () -> calculators.forEach(Calculator::tick), 1, 1);
    }

    @Override
    public void onDisable() {
        calculators.forEach(Calculator::deactivate);
        calculators.clear();
    }

    BlockPalette palette() {
        return palette;
    }

    WasmCore.Compiled compiled() {
        return compiled;
    }

    @Override
    public boolean onCommand(CommandSender sender, Command command, String label, String[] args) {
        String action = args.length > 0 ? args[0] : "";
        if (action.equals("list")) {
            if (calculators.isEmpty()) {
                sender.sendMessage("No calculators yet. Stand where you'd type and run /calc spawn.");
            }
            calculators.forEach(calculator -> sender.sendMessage(calculator.toString()));
            return true;
        }
        if (!(sender instanceof Player player)) {
            sender.sendMessage("Only players can " + (action.isEmpty() ? "do that" : action) + " calculators.");
            return true;
        }
        switch (action) {
            case "spawn" -> {
                BlockFace facing = player.getFacing();
                Placement placement = new Placement(
                        player.getWorld(),
                        player.getLocation().getBlockX(),
                        player.getLocation().getBlockY(),
                        player.getLocation().getBlockZ(),
                        facing);
                Calculator calculator = startCalculator(placement, true);
                if (calculator != null) {
                    savePlacements();
                    player.sendMessage("Built " + calculator + ". Press the buttons on the desk; flip the levers"
                            + " for Shift and Super. Every key block also takes redstone.");
                }
            }
            case "remove" -> nearest(player).ifPresentOrElse(calculator -> {
                calculator.deactivate();
                calculator.demolish();
                calculators.remove(calculator);
                savePlacements();
                player.sendMessage("Removed " + calculator + ".");
            }, () -> player.sendMessage("No calculator within " + (int) COMMAND_RANGE + " blocks."));
            case "reset" -> nearest(player).ifPresentOrElse(calculator -> {
                calculator.restart();
                player.sendMessage("Restarted " + calculator + ".");
            }, () -> player.sendMessage("No calculator within " + (int) COMMAND_RANGE + " blocks."));
            default -> {
                return false;
            }
        }
        return true;
    }

    @Override
    public List<String> onTabComplete(CommandSender sender, Command command, String alias, String[] args) {
        if (args.length != 1) {
            return List.of();
        }
        return List.of("spawn", "remove", "reset", "list").stream()
                .filter(option -> option.startsWith(args[0]))
                .toList();
    }

    private void startCalculator(Placement placement) {
        startCalculator(placement, false);
    }

    private Calculator startCalculator(Placement placement, boolean build) {
        Calculator calculator = new Calculator(this, placement);
        try {
            if (build) {
                calculator.build();
            }
            calculator.activate();
        } catch (RuntimeException e) {
            getLogger().log(Level.SEVERE, "Couldn't start " + calculator, e);
            calculator.deactivate();
            return null;
        }
        calculators.add(calculator);
        return calculator;
    }

    private Optional<Calculator> nearest(Player player) {
        return calculators.stream()
                .filter(calculator -> calculator.distanceSquared(player.getLocation()) <= COMMAND_RANGE * COMMAND_RANGE)
                .min(Comparator.comparingDouble(calculator -> calculator.distanceSquared(player.getLocation())));
    }

    private File placementsFile() {
        return new File(getDataFolder(), "calculators.yml");
    }

    private List<Placement> loadPlacements() {
        List<Placement> placements = new ArrayList<>();
        YamlConfiguration config = YamlConfiguration.loadConfiguration(placementsFile());
        for (Map<?, ?> entry : config.getMapList("calculators")) {
            try {
                World world = getServer().getWorld(String.valueOf(entry.get("world")));
                if (world == null) {
                    getLogger().warning("Skipping a calculator in unloaded world " + entry.get("world"));
                    continue;
                }
                placements.add(new Placement(
                        world,
                        ((Number) entry.get("x")).intValue(),
                        ((Number) entry.get("y")).intValue(),
                        ((Number) entry.get("z")).intValue(),
                        BlockFace.valueOf(String.valueOf(entry.get("facing")))));
            } catch (RuntimeException e) {
                getLogger().log(Level.WARNING, "Skipping a bad calculators.yml entry: " + entry, e);
            }
        }
        return placements;
    }

    private void savePlacements() {
        List<Map<String, Object>> entries = new ArrayList<>();
        for (Calculator calculator : calculators) {
            Placement placement = calculator.placement();
            Map<String, Object> entry = new LinkedHashMap<>();
            entry.put("world", placement.world().getName());
            entry.put("x", placement.x());
            entry.put("y", placement.y());
            entry.put("z", placement.z());
            entry.put("facing", placement.forward().name());
            entries.add(entry);
        }
        YamlConfiguration config = new YamlConfiguration();
        config.set("calculators", entries);
        try {
            config.save(placementsFile());
        } catch (IOException e) {
            getLogger().log(Level.SEVERE, "Couldn't save calculators.yml", e);
        }
    }
}
