// Sums 0..=7, returning 28. Demonstrates loops, scalars, and assignment.
int main() {
    int i = 0;
    int total = 0;
    while (i < 8) {
        total = total + i;
        i = i + 1;
    }
    return total;
}
