// Computes 5! recursively and prints it. Demonstrates functions, parameters,
// calls, and a checked call stack.
#include <iostream>

int factorial(int n) {
    if (n <= 1) {
        return 1;
    }
    return n * factorial(n - 1);
}

int main() {
    std::cout << "5! = " << factorial(5) << std::endl;
    return 0;
}
