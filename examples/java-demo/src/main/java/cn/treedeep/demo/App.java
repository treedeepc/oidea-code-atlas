package cn.treedeep.demo;

public final class App {
    public static void main(String[] args) {
        OrderRepository repository = new InMemoryOrderRepository();
        OrderService service = new OrderService(repository);
        service.create("demo", 128);
    }
}
