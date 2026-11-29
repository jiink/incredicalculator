package incredicalculator.minecraft;

import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.block.Block;
import org.bukkit.block.BlockFace;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Where a calculator stands, with coordinates relative to it. "Forward" is the
 * way the player who built it was facing; "right" is to their right.
 *
 * <p>Block coordinates {@code (right, up, forward)} count whole blocks from
 * the block the player stood in. Point coordinates {@code (a, b, c)} are
 * continuous along the same axes, measured from the center of that block's
 * floor, so block {@code (r, u, f)} spans {@code a} in {@code [r - 0.5, r +
 * 0.5]}, {@code b} in {@code [u, u + 1]} and {@code c} in {@code [f - 0.5, f +
 * 0.5]}.
 */
record Placement(World world, int x, int y, int z, BlockFace forward) {
    Placement {
        if (!forward.isCartesian() || forward.getModY() != 0) {
            throw new IllegalArgumentException("forward must be horizontal: " + forward);
        }
    }

    BlockFace right() {
        return switch (forward) {
            case NORTH -> BlockFace.EAST;
            case EAST -> BlockFace.SOUTH;
            case SOUTH -> BlockFace.WEST;
            default -> BlockFace.NORTH;
        };
    }

    Block block(int right, int up, int fwd) {
        BlockFace r = right();
        return world.getBlockAt(
                x + r.getModX() * right + forward.getModX() * fwd,
                y + up,
                z + r.getModZ() * right + forward.getModZ() * fwd);
    }

    Location point(double a, double b, double c) {
        BlockFace r = right();
        return new Location(
                world,
                x + 0.5 + r.getModX() * a + forward.getModX() * c,
                y + b,
                z + 0.5 + r.getModZ() * a + forward.getModZ() * c,
                0,
                0);
    }

    Vector3f rightVector() {
        BlockFace r = right();
        return new Vector3f(r.getModX(), 0, r.getModZ());
    }

    Vector3f forwardVector() {
        return new Vector3f(forward.getModX(), 0, forward.getModZ());
    }

    /**
     * Maps x to right, y to up and z towards the builder (backwards), for
     * flat things standing upright and facing them.
     */
    Matrix4f facingBuilder() {
        return basis(rightVector(), new Vector3f(0, 1, 0), forwardVector().negate());
    }

    /**
     * Maps x to right, y to forward and z to up, for flat things lying face up
     * and read by someone standing behind them.
     */
    Matrix4f lyingFaceUp() {
        return basis(rightVector(), forwardVector(), new Vector3f(0, 1, 0));
    }

    private static Matrix4f basis(Vector3f x, Vector3f y, Vector3f z) {
        // Column-major: each group of four is one column.
        return new Matrix4f(
                x.x, x.y, x.z, 0,
                y.x, y.y, y.z, 0,
                z.x, z.y, z.z, 0,
                0, 0, 0, 1);
    }
}
