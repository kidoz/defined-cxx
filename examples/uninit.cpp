// Traps on a read of an uninitialized scalar instead of returning garbage.
int main() {
    int x;
    return x;
}
